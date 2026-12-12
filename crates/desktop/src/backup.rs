use crate::storage::{contained_path, reject_reparse_point};
use crate::store::{Store, invalid, read_bounded, read_json};
use aes::{
    Aes256,
    cipher::{
        BlockCipherEncrypt, BlockModeDecrypt, Key, KeyInit as AesKeyInit, KeyIvInit,
        block_padding::Pkcs7,
    },
};
use hmac::{Hmac, Mac};
use riot_verified_core::backup::{allowed_kdf_iterations, ciphertext_range};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Cursor, Read, Seek, Write},
    path::Path,
};
use zeroize::Zeroizing;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAGIC: &[u8] = b"RSBK";
const FORMAT: u8 = 3;
const ITERATIONS: u32 = 600_000;
const PROFILE_DATA: &str = "data/profiles_data.json";
const MANIFEST: &str = "manifest.json";
const MAX_ARCHIVE: u64 = 256 * 1024 * 1024;
const MAX_EXTRACTED: u64 = 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 50_000;

type Authentication = Hmac<Sha256>;

fn hmac(key: &[u8]) -> Authentication {
    Authentication::new_from_slice(key).expect("HMAC accepts any key length")
}

fn keys(
    password: &[u8],
    salt: &[u8],
    iterations: u32,
) -> (Zeroizing<[u8; 32]>, Zeroizing<[u8; 32]>) {
    let master = Zeroizing::new(pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(
        password, salt, iterations,
    ));
    let derive = |label: &[u8]| {
        let mut mac = hmac(master.as_slice());
        mac.update(label);
        Zeroizing::new(mac.finalize().into_bytes().into())
    };
    (
        derive(b"RSBK v3 encryption"),
        derive(b"RSBK v3 authentication"),
    )
}

fn encrypt_block(
    cipher: &Aes256,
    prev: &mut [u8; 16],
    plain: &[u8; 16],
    out: &mut impl Write,
    tag: &mut Authentication,
) -> io::Result<()> {
    let mut xored = [0u8; 16];
    for index in 0..16 {
        xored[index] = plain[index] ^ prev[index];
    }
    let mut block: aes::Block = xored.into();
    cipher.encrypt_block(&mut block);
    let mut ciphertext = [0u8; 16];
    ciphertext.copy_from_slice(&block);
    out.write_all(&ciphertext)?;
    tag.update(&ciphertext);
    prev.copy_from_slice(&ciphertext);
    Ok(())
}

fn seal_file(source: &Path, password: &str, mut out: impl Write) -> io::Result<()> {
    if password.chars().count() < 12 {
        return Err(invalid(
            "Use at least twelve characters for the backup password.",
        ));
    }
    let plain_len = fs::metadata(source)?.len();
    let mut salt = [0; 16];
    let mut iv = [0; 16];
    getrandom::fill(&mut salt).map_err(io::Error::other)?;
    getrandom::fill(&mut iv).map_err(io::Error::other)?;
    let (enc, auth) = keys(password.as_bytes(), &salt, ITERATIONS);
    let mut header = Vec::with_capacity(49);
    header.extend_from_slice(MAGIC);
    header.push(FORMAT);
    header.extend_from_slice(&ITERATIONS.to_be_bytes());
    header.extend_from_slice(&salt);
    header.extend_from_slice(&iv);
    header.extend_from_slice(&plain_len.to_be_bytes());
    let cipher = Aes256::new(&Key::<Aes256>::from(*enc));
    let mut prev = iv;
    let mut tag = hmac(auth.as_slice());
    tag.update(&header);
    out.write_all(&header)?;
    let mut input = File::open(source)?;
    let mut buffer = vec![0u8; 64 * 1024];
    let mut pending: Vec<u8> = Vec::with_capacity(buffer.len() + 16);
    let mut start = 0;
    loop {
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        pending.extend_from_slice(&buffer[..read]);
        while pending.len() - start > 16 {
            let mut plain = [0u8; 16];
            plain.copy_from_slice(&pending[start..start + 16]);
            encrypt_block(&cipher, &mut prev, &plain, &mut out, &mut tag)?;
            start += 16;
        }
        if start > 0 {
            pending.drain(..start);
            start = 0;
        }
    }
    let tail = &pending[start..];
    if tail.len() == 16 {
        let mut plain = [0u8; 16];
        plain.copy_from_slice(tail);
        encrypt_block(&cipher, &mut prev, &plain, &mut out, &mut tag)?;
        encrypt_block(&cipher, &mut prev, &[16u8; 16], &mut out, &mut tag)?;
    } else {
        let pad_len = u8::try_from(16 - tail.len()).expect("tail is within one block");
        let mut plain = [0u8; 16];
        plain[..tail.len()].copy_from_slice(tail);
        plain[tail.len()..].fill(pad_len);
        encrypt_block(&cipher, &mut prev, &plain, &mut out, &mut tag)?;
    }
    out.write_all(&tag.finalize().into_bytes())?;
    Ok(())
}

fn check_header(bytes: &[u8]) -> io::Result<()> {
    if !bytes.starts_with(MAGIC) || bytes.get(MAGIC.len()) != Some(&FORMAT) {
        return Err(invalid(
            "The file is not a supported Riot Account Quickswap backup.",
        ));
    }
    Ok(())
}

pub fn check_format(source: &Path) -> io::Result<()> {
    let mut head = [0; MAGIC.len() + 1];
    File::open(source)?.read_exact(&mut head)?;
    check_header(&head)
}

fn unseal(container: &[u8], password: &str) -> io::Result<Zeroizing<Vec<u8>>> {
    let damaged = || invalid("Wrong password or damaged backup file.");
    check_header(container)?;
    let (start, end) = ciphertext_range(container.len())
        .ok_or_else(|| invalid("The backup length is invalid."))?;
    let iterations = u32::from_be_bytes(container[5..9].try_into().unwrap());
    if !allowed_kdf_iterations(iterations) || password.is_empty() {
        return Err(damaged());
    }
    let (key, auth) = keys(password.as_bytes(), &container[9..25], iterations);
    let mut tag = hmac(auth.as_slice());
    tag.update(&container[..end]);
    tag.verify_slice(&container[end..]).map_err(|_| damaged())?;
    let iv: &[u8; 16] = container[25..41].try_into().unwrap();
    let expected_len = u64::from_be_bytes(container[41..49].try_into().unwrap());
    let payload = Zeroizing::new(
        cbc::Decryptor::<Aes256>::new((&*key).into(), iv.into())
            .decrypt_padded_vec::<Pkcs7>(&container[start..end])
            .map_err(|_| damaged())?,
    );
    if payload.is_empty() || payload.len() as u64 != expected_len {
        return Err(damaged());
    }
    Ok(payload)
}

pub fn export(store: &Store, target: &Path, password: &str) -> io::Result<usize> {
    let profiles = store.profiles();
    if profiles.is_empty() {
        return Err(invalid("Add at least one account before exporting."));
    }
    let parent = target
        .parent()
        .ok_or_else(|| invalid("Choose a backup folder."))?;
    if parent
        .canonicalize()?
        .starts_with(store.root().canonicalize()?)
    {
        return Err(invalid(
            "Save the backup outside the Riot Account Quickswap data folder.",
        ));
    }
    let mut zip_temp = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut zip = ZipWriter::new(zip_temp.as_file_mut());
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(MANIFEST, options)?;
        serde_json::to_writer(
            &mut zip,
            &json!({
                "app": "RiotAccountQuickswap", "profile_count": profiles.len(),
                "profiles": profiles.iter().map(|profile| &profile.profile_name).collect::<Vec<_>>(),
            }),
        )?;
        zip.start_file(PROFILE_DATA, options)?;
        zip.write_all(&store.encode_profiles()?)?;
        let mut total = 0;
        let mut archived = HashSet::new();
        for profile in profiles {
            let name = &profile.directory_name;
            let directory = store.profile_directory(name)?;
            if directory.exists() {
                append_path(
                    &mut zip,
                    &directory,
                    &format!("profiles/{name}"),
                    &mut total,
                    0,
                )?;
            }
            if let Some(path) = store.local_background(&profile.custom_background_image)?
                && path.is_file()
            {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or_else(|| invalid("Invalid background name."))?;
                if archived.insert(name.to_ascii_lowercase()) {
                    append_path(
                        &mut zip,
                        &path,
                        &format!("backgrounds/{name}"),
                        &mut total,
                        0,
                    )?;
                }
            }
        }
        zip.finish()?;
    }
    if zip_temp.as_file().metadata()?.len() > MAX_ARCHIVE - 97 {
        return Err(invalid("The backup is too large."));
    }
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    seal_file(zip_temp.path(), password, &mut output)?;
    output.as_file().sync_all()?;
    output.persist(target).map_err(|error| error.error)?;
    Ok(profiles.len())
}

fn append_path(
    zip: &mut ZipWriter<impl Write + Seek>,
    path: &Path,
    name: &str,
    total: &mut u64,
    depth: usize,
) -> io::Result<()> {
    if depth > 32 {
        return Err(invalid("The backup is nested too deeply."));
    }
    reject_reparse_point(path)?;
    let metadata = fs::metadata(path)?;
    if metadata.is_dir() {
        for child in fs::read_dir(path)? {
            let child = child?;
            let leaf = child.file_name();
            let leaf = leaf
                .to_str()
                .ok_or_else(|| invalid("A profile contains a non-Unicode filename."))?;
            append_path(
                zip,
                &child.path(),
                &format!("{name}/{leaf}"),
                total,
                depth + 1,
            )?;
        }
        return Ok(());
    }
    if !metadata.is_file() {
        return Err(invalid("A backup entry is not a regular file."));
    }
    *total = total.saturating_add(metadata.len());
    if *total > MAX_EXTRACTED {
        return Err(invalid("The backup is too large."));
    }
    zip.start_file(
        name,
        SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
    )?;
    let mut file = File::open(path)?;
    if io::copy(&mut Read::by_ref(&mut file).take(metadata.len() + 1), zip)? != metadata.len() {
        return Err(invalid("A profile file changed during export."));
    }
    Ok(())
}

pub fn import(store: &mut Store, source: &Path, password: &str) -> io::Result<usize> {
    if store
        .config(crate::session::OWNER_KEY)
        .as_str()
        .is_some_and(|owner| !owner.is_empty())
    {
        return Err(invalid(
            "Stop the running account before restoring a backup.",
        ));
    }
    let container = read_bounded(File::open(source)?, MAX_ARCHIVE)?;
    if container.len() as u64 > MAX_ARCHIVE {
        return Err(invalid("The backup is too large."));
    }
    let plain = unseal(&container, password)?;
    drop(container);
    let staging = tempfile::Builder::new()
        .prefix(".restore-")
        .tempdir_in(store.root())?;
    extract(&plain, staging.path())?;
    let manifest: Value = read_json(&staging.path().join(MANIFEST))?
        .ok_or_else(|| invalid("The backup manifest is missing."))?;
    // Backups made before the rename carry the old app id and stay restorable.
    if !matches!(
        manifest["app"].as_str(),
        Some("RiotAccountQuickswap" | "RiotSwitcher")
    ) {
        return Err(invalid("The backup belongs to a different application."));
    }
    let candidate = Store::open(staging.path().to_owned())?;
    if candidate.quarantined_data_file() {
        return Err(invalid("The backup profile list is damaged."));
    }
    store.activate_backup(&candidate)
}

fn extract(plain: &[u8], root: &Path) -> io::Result<()> {
    let mut archive = ZipArchive::new(Cursor::new(plain))?;
    if archive.len() > MAX_ENTRIES {
        return Err(invalid("The backup has too many entries."));
    }
    let mut paths = HashSet::new();
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let entry = archive.by_index(index)?;
        let name = entry.name().map_err(io::Error::other)?.replace('\\', "/");
        let relative = name.strip_suffix('/').unwrap_or(&name);
        if relative != MANIFEST
            && relative != PROFILE_DATA
            && !relative.starts_with("profiles/")
            && !relative.starts_with("backgrounds/")
        {
            continue;
        }
        if entry.is_symlink() || !paths.insert(relative.to_lowercase()) {
            return Err(invalid(
                "The backup contains duplicate paths or symbolic links.",
            ));
        }
        let target = contained_path(root, relative, true)?;
        if entry.is_dir() {
            fs::create_dir_all(target)?;
            continue;
        }
        let size = entry.size();
        total = total.saturating_add(size);
        if total > MAX_EXTRACTED {
            return Err(invalid("The unpacked backup is too large."));
        }
        fs::create_dir_all(
            target
                .parent()
                .ok_or_else(|| invalid("Invalid backup entry."))?,
        )?;
        let mut dest = File::create_new(target)?;
        if io::copy(&mut entry.take(size + 1), &mut dest)? != size {
            return Err(invalid("A backup entry has an invalid length."));
        }
    }
    if !paths.contains(MANIFEST) || !paths.contains(PROFILE_DATA) {
        return Err(invalid(
            "The backup is missing its manifest or profile list.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Profile;
    use std::io::ErrorKind;

    #[test]
    fn current_backup_restores_sessions_and_backgrounds() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let mut source = Store::open(temp.path().join("source"))?;
        let upload = source.import_background(b"sample image", "png")?;
        let preset = "preset/13.webp";
        for (name, background) in [("Upload", upload.as_str()), ("Preset", preset)] {
            let mut profile = Profile::empty();
            profile.profile_name = name.into();
            profile.custom_background_image = background.into();
            source.save_profile(None, profile)?;
        }
        let session = "client.config.yaml";
        let data = b"test session";
        fs::write(
            source
                .profile_directory(&source.profiles()[0].directory_name)?
                .join(session),
            data,
        )?;

        let archive = temp.path().join("account.zip");
        let password = "test backup passphrase";
        assert_eq!(export(&source, &archive, password)?, 2);
        check_format(&archive)?;
        let mut restored = Store::open(temp.path().join("restored"))?;
        assert_eq!(import(&mut restored, &archive, password)?, 2);
        let restored_profile = |name: &str| {
            restored
                .profiles()
                .iter()
                .find(|profile| profile.profile_name == name)
                .unwrap_or_else(|| panic!("missing restored profile {name}"))
        };
        let uploaded = restored_profile("Upload");
        assert_eq!(
            fs::read(
                restored
                    .profile_directory(&uploaded.directory_name)?
                    .join(session)
            )?,
            data
        );
        let background = restored
            .local_background(&uploaded.custom_background_image)?
            .unwrap();
        assert_eq!(fs::read(background)?, b"sample image");
        assert_eq!(restored_profile("Preset").custom_background_image, preset);
        Ok(())
    }

    #[test]
    fn streaming_seal_roundtrips_at_block_boundaries() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        // 15/16/17 cover pad-tail, full-pad-block and two-block tails; 65536/65537
        // cover an exact read-chunk boundary and a one-byte spill into the next read.
        for len in [15usize, 16, 17, 65536, 65537] {
            let plain: Vec<u8> = (0..len)
                .map(|index| u8::try_from(index % 251).expect("modulo fits u8"))
                .collect();
            let source = temp.path().join(format!("plain-{len}"));
            fs::write(&source, &plain)?;
            let mut sealed = Vec::new();
            seal_file(&source, "test backup passphrase", &mut sealed)?;
            assert_eq!(
                unseal(&sealed, "test backup passphrase")?.as_slice(),
                plain.as_slice(),
                "len {len}"
            );
        }
        let mut sealed = Vec::new();
        seal_file(
            &temp.path().join("plain-16"),
            "test backup passphrase",
            &mut sealed,
        )?;
        assert!(unseal(&sealed, "wrong backup passphrase").is_err());
        Ok(())
    }

    #[test]
    fn rejects_unsupported_version_at_file_selection() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let archive = temp.path().join("account.zip");
        fs::write(&archive, b"RSBK\xff")?;
        assert_eq!(
            check_format(&archive).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        Ok(())
    }
}

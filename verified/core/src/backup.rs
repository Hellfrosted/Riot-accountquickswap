use vstd::prelude::*;

verus! {

pub open spec fn header_size(version: u8) -> Option<nat> {
    if version == 1 { Some(29) } else if version == 2 { Some(49) } else { None }
}

/// Bounds the slices that the backup decoder will pass to its cryptography library.
pub fn ciphertext_range(version: u8, len: usize) -> (range: Option<(usize, usize)>)
    ensures
        range is Some ==> {
            let (start, end) = range->Some_0;
            header_size(version) == Some(start as nat)
                && end + 32 == len
                && start + 16 <= end
                && (end - start) % 16 == 0
        },
        range is None ==> match header_size(version) {
            Some(start) => len < start + 16 + 32 || (len - 32 - start) % 16 != 0,
            None => true,
        },
{
    let start: usize = match version {
        1 => 29,
        2 => 49,
        _ => return None,
    };
    if len < start + 16 + 32 {
        return None;
    }
    let end = len - 32;
    if !(end - start).is_multiple_of(16) {
        return None;
    }
    Some((start, end))
}

#[allow(clippy::manual_range_contains)]
pub fn allowed_kdf_iterations(rounds: u32) -> (valid: bool)
    ensures valid == (100_000 <= rounds <= 2_000_000),
{
    rounds >= 100_000 && rounds <= 2_000_000
}

}

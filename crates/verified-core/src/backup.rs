use vstd::prelude::*;

verus! {

/// Ciphertext slice bounds for the decoder.
#[must_use]
pub const fn ciphertext_range(len: usize) -> (range: Option<(usize, usize)>)
    ensures
        range is Some ==> {
            let (start, end) = range->Some_0;
            start == 49
                && end + 32 == len
                && start + 16 <= end
                && (end - start) % 16 == 0
        },
        range is None ==> len < 49 + 16 + 32 || (len - 32 - 49) % 16 != 0,
{
    let start = 49;
    if len < start + 16 + 32 {
        return None;
    }
    let end = len - 32;
    if !(end - start).is_multiple_of(16) {
        return None;
    }
    Some((start, end))
}

/// PBKDF2 iteration bounds for the decoder.
#[must_use]
pub const fn allowed_kdf_iterations(rounds: u32) -> (valid: bool)
    ensures valid == (100_000 <= rounds <= 2_000_000),
{
    rounds >= 100_000 && rounds <= 2_000_000
}

}

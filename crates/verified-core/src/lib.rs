//! Verus-proved policies; contracts in `ensures` clauses — see crate README.

use vstd::prelude::*;

/// Backup container bounds.
pub mod backup;
/// Session-switch lifecycle transitions.
pub mod lifecycle;
/// Lexical relative-path recognition.
pub mod paths;
/// Which profile supplies shared settings.
pub mod settings;
/// INI value replacement.
pub mod video;

verus! {

pub open spec fn allowed_byte(byte: u8) -> bool {
    (b'A' <= byte <= b'Z')
        || (b'a' <= byte <= b'z')
        || (b'0' <= byte <= b'9')
        || byte == b'_'
        || byte == b'-'
}

// Keep executable comparisons aligned with the arithmetic spec; no range API is needed.
const fn is_allowed_byte(byte: u8) -> (allowed: bool)
    ensures
        allowed == allowed_byte(byte),
{
    (b'A' <= byte && byte <= b'Z')
        || (b'a' <= byte && byte <= b'z')
        || (b'0' <= byte && byte <= b'9')
        || byte == b'_'
        || byte == b'-'
}

/// Checks only length and the ASCII alphabet, not platform-specific name rules.
#[expect(clippy::ptr_arg, reason = "Vec matches the verified sequence model")]
#[must_use]
pub fn safe_component(bytes: &Vec<u8>) -> (safe: bool)
    ensures
        safe == (0 < bytes.len() <= 128
            && forall|i: int| 0 <= i < bytes.len() ==> allowed_byte(#[trigger] bytes[i])),
{
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    let mut index: usize = 0;
    while index < bytes.len()
        invariant
            0 < bytes.len() <= 128,
            index <= bytes.len(),
            forall|i: int| 0 <= i < index ==> allowed_byte(#[trigger] bytes[i]),
        decreases bytes.len() - index,
    {
        if !is_allowed_byte(bytes[index]) {
            return false;
        }
        index += 1;
    }
    true
}

/// First vacant index in `occupied`; naming/filesystem checks are the caller's.
#[expect(clippy::ptr_arg, reason = "Vec matches the verified sequence model")]
#[must_use]
pub fn choose_slot(occupied: &Vec<bool>) -> (slot: usize)
    ensures
        slot <= occupied.len(),
        forall|i: int| 0 <= i < slot ==> occupied[i],
        slot < occupied.len() ==> !occupied[slot as int],
{
    let mut slot: usize = 0;
    while slot < occupied.len()
        invariant
            slot <= occupied.len(),
            forall|i: int| 0 <= i < slot ==> occupied[i],
        decreases occupied.len() - slot,
    {
        if !occupied[slot] {
            return slot;
        }
        slot += 1;
    }
    slot
}

}

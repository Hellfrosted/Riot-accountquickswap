use vstd::prelude::*;

pub mod backup;
pub mod lifecycle;
pub mod paths;
pub mod settings;
pub mod video;

verus! {

/// The ASCII alphabet accepted by the component boundary.
pub open spec fn allowed_byte(byte: u8) -> bool {
    (b'A' <= byte <= b'Z')
        || (b'a' <= byte <= b'z')
        || (b'0' <= byte <= b'9')
        || byte == b'_'
        || byte == b'-'
}

// Keep executable comparisons aligned with the arithmetic spec; no range API is needed.
#[allow(clippy::manual_range_contains)]
fn is_allowed_byte(byte: u8) -> (allowed: bool)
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
// The public boundary uses Vec to match the verified indexing and sequence model.
#[allow(clippy::ptr_arg)]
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

/// Returns the first vacant candidate index, or `occupied.len()` if none is vacant.
///
/// Candidate naming and filesystem checks belong to the caller. This function
/// only selects from the supplied occupancy snapshot.
// Retain the Vec API used by the caller and its verified sequence model.
#[allow(clippy::ptr_arg)]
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

use vstd::prelude::*;

verus! {

pub open spec fn separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

pub open spec fn filename_byte(byte: u8) -> bool {
    byte >= 32 && byte != b':' && byte != b'<' && byte != b'>'
        && byte != b'"' && byte != b'|' && byte != b'?' && byte != b'*'
        && !separator(byte)
}

pub open spec fn component_end(byte: u8) -> bool {
    filename_byte(byte) && byte != b'.' && byte != b' '
}

/// A Windows relative path with nonempty segments and no ambiguous segment suffix.
pub open spec fn relative_path(bytes: Seq<u8>, allow_nested: bool) -> bool {
    bytes.len() > 0
        && component_end(bytes[bytes.len() - 1])
        && forall|i: int| 0 <= i < bytes.len() ==> (
            filename_byte(#[trigger] bytes[i])
                || (allow_nested && separator(bytes[i]) && i > 0 && component_end(bytes[i - 1]))
        )
}

fn is_filename_byte(byte: u8) -> (valid: bool)
    ensures valid == filename_byte(byte),
{
    byte >= 32 && byte != b':' && byte != b'<' && byte != b'>'
        && byte != b'"' && byte != b'|' && byte != b'?' && byte != b'*'
        && byte != b'/' && byte != b'\\'
}

fn is_component_end(byte: u8) -> (valid: bool)
    ensures valid == component_end(byte),
{
    is_filename_byte(byte) && byte != b'.' && byte != b' '
}

/// Checks lexical path structure. The filesystem adapter handles devices and reparse points.
pub fn is_relative_path(bytes: &[u8], allow_nested: bool) -> (valid: bool)
    ensures valid == relative_path(bytes@, allow_nested),
{
    if bytes.is_empty() || !is_component_end(bytes[bytes.len() - 1]) {
        return false;
    }

    let mut index = 0;
    while index < bytes.len()
        invariant
            bytes.len() > 0,
            index <= bytes.len(),
            component_end(bytes@[bytes.len() - 1]),
            forall|i: int| 0 <= i < index ==> (
                filename_byte(#[trigger] bytes@[i])
                    || (allow_nested && separator(bytes@[i]) && i > 0 && component_end(bytes@[i - 1]))
            ),
        decreases bytes.len() - index,
    {
        let byte = bytes[index];
        if !is_filename_byte(byte)
            && !(allow_nested && (byte == b'/' || byte == b'\\')
                && index > 0 && is_component_end(bytes[index - 1]))
        {
            return false;
        }
        index += 1;
    }
    true
}

}

use vstd::prelude::*;

verus! {

pub open spec fn digit(byte: u8) -> bool {
    b'0' <= byte <= b'9'
}

/// Accepts a bounded ASCII number token fit for replacing a single INI value.
#[allow(clippy::manual_range_contains)]
pub fn decimal_token(bytes: &[u8], allow_dot: bool) -> (valid: bool)
    ensures
        valid ==> 0 < bytes.len() <= 16,
        valid ==> exists|i: int| 0 <= i < bytes.len() && digit(#[trigger] bytes@[i]),
        valid ==> forall|i: int| 0 <= i < bytes.len() ==>
            digit(#[trigger] bytes@[i]) || (allow_dot && bytes@[i] == b'.'),
        valid ==> forall|i: int, j: int|
            0 <= i < j < bytes.len() && #[trigger] bytes@[i] == b'.' ==> #[trigger] bytes@[j] != b'.',
{
    if bytes.is_empty() || bytes.len() > 16 {
        return false;
    }
    let mut index = 0;
    let mut dot_seen = false;
    let mut digit_seen = false;
    while index < bytes.len()
        invariant
            0 < bytes.len() <= 16,
            index <= bytes.len(),
            digit_seen ==> exists|i: int| 0 <= i < index && digit(#[trigger] bytes@[i]),
            forall|i: int| 0 <= i < index ==>
                digit(#[trigger] bytes@[i]) || (allow_dot && dot_seen && bytes@[i] == b'.'),
            forall|i: int, j: int|
                0 <= i < j < index && #[trigger] bytes@[i] == b'.' ==> #[trigger] bytes@[j] != b'.',
        decreases bytes.len() - index,
    {
        let byte = bytes[index];
        if b'0' <= byte && byte <= b'9' {
            digit_seen = true;
        } else if byte == b'.' && allow_dot && !dot_seen {
            dot_seen = true;
        } else {
            return false;
        }
        index += 1;
    }
    digit_seen
}

fn append_range(output: &mut Vec<u8>, source: &[u8], start: usize, end: usize)
    requires start <= end <= source.len(),
    ensures final(output)@ == old(output)@ + source@.subrange(start as int, end as int),
{
    let mut index = start;
    while index < end
        invariant
            start <= index <= end <= source.len(),
            output@ == old(output)@ + source@.subrange(start as int, index as int),
        decreases end - index,
    {
        output.push(source[index]);
        proof {
            assert(source@.subrange(start as int, index as int + 1)
                =~= source@.subrange(start as int, index as int).push(source@[index as int]));
        }
        index += 1;
    }
}

/// Replace exactly the selected bytes. All bytes outside the span keep their order and value.
pub fn replace_value(input: &[u8], start: usize, end: usize, value: &[u8])
    -> (output: Option<Vec<u8>>)
    ensures
        output is Some <==> start <= end <= input.len(),
        output is Some ==> output->Some_0@
            == input@.subrange(0, start as int) + value@ + input@.subrange(end as int, input.len() as int),
{
    if start > end || end > input.len() {
        return None;
    }
    let mut output = Vec::new();
    append_range(&mut output, input, 0, start);
    append_range(&mut output, value, 0, value.len());
    append_range(&mut output, input, end, input.len());
    proof {
        assert(value@.subrange(0, value.len() as int) =~= value@);
    }
    Some(output)
}

}

verus! {

pub open spec fn ends_with_prefix(text: Seq<u8>, end: int, needle: Seq<u8>, length: int) -> bool {
    &&& 0 <= length <= end <= text.len()
    &&& length <= needle.len()
    &&& forall |i: int| 0 <= i < length ==> #[trigger] needle[i] == text[end - length + i]
}

pub open spec fn has_literal(text: Seq<u8>, needle: Seq<u8>) -> bool {
    exists |end: int| 0 <= end <= text.len()
        && #[trigger] ends_with_prefix(text, end, needle, needle.len() as int)
}

pub open spec fn literal_result(text: Seq<u8>, needle: Seq<u8>, found: bool) -> bool {
    &&& found ==> has_literal(text, needle)
    &&& !found ==> !has_literal(text, needle)
}

pub open spec fn border(needle: Seq<u8>, end: int, length: int) -> bool {
    length < end && ends_with_prefix(needle, end, needle, length)
}

pub open spec fn maximal_border(needle: Seq<u8>, end: int, length: int) -> bool {
    &&& border(needle, end, length)
    &&& forall |k: int| length < k < end ==> !#[trigger] border(needle, end, k)
}

pub open spec fn border_table(needle: Seq<u8>, table: Seq<usize>) -> bool {
    &&& table.len() <= needle.len()
    &&& forall |i: int| 0 <= i < table.len() ==> maximal_border(needle, i + 1, #[trigger] table[i] as int)
}

pub open spec fn extension(needle: Seq<u8>, previous: int, byte: u8, length: int) -> bool {
    &&& 0 < length <= needle.len()
    &&& ends_with_prefix(needle, previous, needle, length - 1)
    &&& needle[length - 1] == byte
}

pub open spec fn best_extension(needle: Seq<u8>, previous: int, byte: u8, length: int) -> bool {
    &&& 0 <= length <= previous + 1
    &&& (length > 0 ==> extension(needle, previous, byte, length))
    &&& forall |k: int| length < k <= previous + 1 ==> !#[trigger] extension(needle, previous, byte, k)
}

pub open spec fn prefix_extension_rule(needle: Seq<u8>, original: usize, byte: u8, result: usize) -> bool {
    best_extension(needle, original as int, byte, result as int)
}

pub open spec fn border_build_rule(needle: Seq<u8>, result: Seq<usize>) -> bool {
    result.len() == needle.len() && border_table(needle, result)
}

pub open spec fn max_matching_prefix(text: Seq<u8>, end: int, needle: Seq<u8>, length: int) -> bool {
    &&& ends_with_prefix(text, end, needle, length)
    &&& forall |k: int| length < k <= needle.len() ==> !#[trigger] ends_with_prefix(text, end, needle, k)
}
}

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

proof fn nested_suffix(
    text: Seq<u8>, end: int, needle: Seq<u8>, length: int, shorter: int,
)
    requires ends_with_prefix(text, end, needle, length), 0 <= shorter <= length,
    ensures ends_with_prefix(text, end, needle, shorter)
        <==> ends_with_prefix(needle, length, needle, shorter),
{
    assert forall |i: int| 0 <= i < shorter implies
        #[trigger] text[end - shorter + i] == needle[length - shorter + i] by {
        assert(0 <= length - shorter + i < length);
    };
}

proof fn reduce_extension(needle: Seq<u8>, original: int, current: int, next: int, byte: u8)
    requires
        ends_with_prefix(needle, original, needle, current),
        maximal_border(needle, current, next),
        needle[current] != byte,
    ensures
        ends_with_prefix(needle, original, needle, next),
        forall |k: int| next < k <= current ==> !#[trigger] extension(needle, original, byte, k + 1),
{
    nested_suffix(needle, original, needle, current, next);
    assert forall |k: int| next < k <= current implies !#[trigger] extension(needle, original, byte, k + 1) by {
        nested_suffix(needle, original, needle, current, k);
        if k < current {
            assert(!border(needle, current, k));
        }
    };
}

proof fn suffix_extension(text: Seq<u8>, end: int, needle: Seq<u8>, k: int)
    requires 0 <= end < text.len(), 0 < k <= needle.len(),
    ensures ends_with_prefix(text, end + 1, needle, k) <==>
        (ends_with_prefix(text, end, needle, k - 1) && needle[k - 1] == text[end]),
{
    if ends_with_prefix(text, end + 1, needle, k) {
        assert(needle[k - 1] == text[end]);
    } else if ends_with_prefix(text, end, needle, k - 1) && needle[k - 1] == text[end] {
        assert forall |i: int| 0 <= i < k implies #[trigger] needle[i] == text[end + 1 - k + i] by {
            if i == k - 1 { assert(end + 1 - k + i == end); }
        };
    }
}

proof fn extend_border(needle: Seq<u8>, end: int, previous: int, next: int)
    requires
        0 < end < needle.len(),
        maximal_border(needle, end, previous),
        best_extension(needle, previous, needle[end], next),
    ensures maximal_border(needle, end + 1, next),
{
    assert(next <= end);
    if next > 0 {
        nested_suffix(needle, end, needle, previous, next - 1);
        suffix_extension(needle, end, needle, next);
    }
    assert(border(needle, end + 1, next));
    assert forall |k: int| next < k < end + 1 implies !#[trigger] border(needle, end + 1, k) by {
        suffix_extension(needle, end, needle, k);
        if k - 1 <= previous {
            nested_suffix(needle, end, needle, previous, k - 1);
            assert(!extension(needle, previous, needle[end], k));
        } else {
            assert(!border(needle, end, k - 1));
        }
    };
}

proof fn extend_match(text: Seq<u8>, end: int, needle: Seq<u8>, previous: int, next: int)
    requires
        0 <= end < text.len(), previous < needle.len(),
        max_matching_prefix(text, end, needle, previous),
        best_extension(needle, previous, text[end], next),
    ensures max_matching_prefix(text, end + 1, needle, next),
{
    if next > 0 {
        nested_suffix(text, end, needle, previous, next - 1);
        suffix_extension(text, end, needle, next);
    }
    assert(ends_with_prefix(text, end + 1, needle, next));
    assert forall |k: int| next < k <= needle.len() implies !#[trigger] ends_with_prefix(text, end + 1, needle, k) by {
        suffix_extension(text, end, needle, k);
        if k - 1 <= previous {
            nested_suffix(text, end, needle, previous, k - 1);
            assert(!extension(needle, previous, text[end], k));
        } else {
            assert(!ends_with_prefix(text, end, needle, k - 1));
        }
    };
}
}

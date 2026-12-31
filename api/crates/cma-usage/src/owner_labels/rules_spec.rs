verus! {
use super::literal::has_literal;

pub open spec fn ascii_hex_digit(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
}

pub open spec fn uuid_byte(byte: u8, offset: int) -> bool {
    if set![8int, 13int, 18int, 23int].contains(offset) { byte == 45 } else { ascii_hex_digit(byte) }
}

pub open spec fn uuid_window(text: Seq<u8>, offset: int) -> bool {
    forall |i: int| 0 <= i < 36 ==> uuid_byte(#[trigger] text[offset + i], i)
}

pub open spec fn has_uuid_window(text: Seq<u8>) -> bool {
    exists |offset: int| 0 <= offset && offset + 36 <= text.len()
        && #[trigger] uuid_window(text, offset)
}

pub open spec fn label_token_byte(byte: u8) -> bool {
    ascii_hex_digit(byte) || byte == b'-'
}

proof fn filter_push_len(prefix: Seq<u8>, byte: u8)
    ensures prefix.push(byte).filter(|part: u8| part == b'-').len()
        == prefix.filter(|part: u8| part == b'-').len() + (if byte == b'-' { 1int } else { 0int }),
{
    prefix.lemma_filter_push(byte, |part: u8| part == b'-');
}

pub open spec fn token_end_rule(text: Seq<u8>, start: usize, result: (usize, usize)) -> bool {
    let (end, hyphens) = result;
    &&& start <= end <= text.len()
    &&& (end < text.len() ==> !label_token_byte(text[end as int]))
    &&& forall |i: int| start <= i < end ==> label_token_byte(#[trigger] text[i])
    &&& hyphens as int == text.subrange(start as int, end as int).filter(|byte: u8| byte == b'-').len()
}

pub open spec fn identifier_token(text: Seq<u8>, start: int, end: int) -> bool {
    let count = text.subrange(start, end).filter(|byte: u8| byte == b'-').len();
    &&& 0 <= start <= end <= text.len()
    &&& (start == 0 || !label_token_byte(text[start - 1]))
    &&& (end == text.len() || !label_token_byte(text[end]))
    &&& (forall |i: int| start <= i < end ==> label_token_byte(#[trigger] text[i]))
    &&& (end - start == 36 && count == 4 || end - start >= 32 && count == 0)
}

pub open spec fn has_identifier_token(text: Seq<u8>) -> bool {
    exists |start: int, end: int| 0 <= start <= end <= text.len()
        && #[trigger] identifier_token(text, start, end)
}

pub open spec fn identifier_result_rule(text: Seq<u8>, result: bool) -> bool {
    result <==> contains_identifier_rule(text)
}

pub open spec fn contains_identifier_rule(text: Seq<u8>) -> bool {
    has_literal(text, seq![115u8, 98u8, 120u8, 95u8])
        || has_uuid_window(text)
        || has_identifier_token(text)
}

pub open spec fn public_label_result(text: Seq<u8>, subject: Seq<u8>, accepted: bool) -> bool {
    accepted <==> public_label_rule(text, subject)
}

pub open spec fn public_label_rule(text: Seq<u8>, subject: Seq<u8>) -> bool {
    &&& text.len() > 0
    &&& !has_literal(text, subject)
    &&& !contains_identifier_rule(text)
    &&& crate::report_validation::control_free(text)
}

pub open spec fn label_hex_rule(byte: u8, result: bool) -> bool {
    result <==> ascii_hex_digit(byte)
}

pub open spec fn label_uuid_delimiter_rule(at: usize, result: bool) -> bool {
    result <==> set![8usize, 13usize, 18usize, 23usize].contains(at)
}

pub open spec fn label_uuid_window_rule(text: Seq<u8>, start: usize, result: bool) -> bool {
    result <==> uuid_window(text, start as int)
}

pub open spec fn label_uuid_scan_rule(text: Seq<u8>, result: bool) -> bool {
    result <==> has_uuid_window(text)
}

pub open spec fn label_token_scan_rule(text: Seq<u8>, result: bool) -> bool {
    result <==> has_identifier_token(text)
}
}

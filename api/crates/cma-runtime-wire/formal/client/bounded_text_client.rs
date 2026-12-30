use cma_runtime_wire::{bounded_wire_text, home_volume};

verus! {

pub fn check_bounded_text(value: &str, maximum: usize, require_trimmed: bool) {
    let valid = bounded_wire_text(value, maximum, require_trimmed);
    let ghost text = value@;
    let ghost span_ok = 0 < value.spec_bytes().len() <= maximum;
    let ghost padded = text.len() > 0
        && (text.first().is_whitespace() || text.last().is_whitespace());
    let ghost contains_control = exists |i: int| 0 <= i < text.len() && {
        let code = (#[trigger] text[i]) as u32;
        code <= 31 || 126 < code < 160
    };
    assert(valid == (span_ok && !contains_control && !(require_trimmed && padded))); // checks bounded_text_rule with check_bounded_text in bounded_text::volume_identifier_keeps_byte_limit_and_unicode_edges
}

pub fn check_volume_identifier(value: &str) {
    let valid = home_volume::identifier(value);
    let ghost text = value@;
    let ghost rejected = value.spec_bytes().len() == 0 || value.spec_bytes().len() > 256
        || (text.len() > 0 && (text[0].is_whitespace() || text[text.len() - 1].is_whitespace()))
        || (exists |i: int| 0 <= i < text.len() && {
            let code = (#[trigger] text[i]) as u32;
            code <= 31 || 126 < code < 160
        });
    assert(!valid == rejected); // checks volume_identifier_rule with check_volume_identifier in bounded_text::volume_identifier_keeps_byte_limit_and_unicode_edges
}

}

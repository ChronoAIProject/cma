use cma_runtime_wire::provider_finality::{
    digest, identifier, provider_finality_digest_rule, provider_finality_identifier_rule,
};

verus! {

pub fn check_provider_finality_identifier(value: &str) {
    let accepted = identifier(value);
    let ghost text = value@;
    let ghost controls = exists |i: int| 0 <= i < text.len() && {
        let code = (#[trigger] text[i]) as u32;
        code <= 31 || 126 < code <= 159
    };
    let ghost padded = text.len() > 0
        && (text[0].is_whitespace() || text[text.len() - 1].is_whitespace());
    let ghost refused = value.spec_bytes().len() == 0 || value.spec_bytes().len() >= 513
        || padded || controls;
    assert(!accepted == refused); // checks provider_finality_identifier_rule with check_provider_finality_identifier in provider_finality::identifier_keeps_utf8_byte_limit_trim_and_controls
}

pub fn check_provider_finality_digest(value: &str) {
    let accepted = digest(value);
    let ghost bytes = value.spec_bytes();
    let ghost forbidden = exists |i: int| 0 <= i < bytes.len() && {
        let byte = #[trigger] bytes[i];
        byte < b'0' || b'9' < byte < b'a' || b'f' < byte
    };
    assert(accepted == (bytes.len() == 64 && !forbidden)); // checks provider_finality_digest_rule with check_provider_finality_digest in provider_finality::digest_keeps_exact_width_and_lowercase_alphabet
}

proof fn provider_finality_ascii_length(n: nat)
    ensures vstd::utf8::encode_utf8(Seq::new(n, |_: int| 'x')).len() == n
    decreases n
{
    let text = Seq::new(n, |_: int| 'x');
    if n > 0 {
        let previous = Seq::new((n - 1) as nat, |_: int| 'x');
        provider_finality_ascii_length((n - 1) as nat);
        assert(text =~= previous.push('x'));
        vstd::utf8::encode_utf8_push(previous, 'x');
        assert(vstd::utf8::encode_utf8(seq!['x']).len() == 1) by (compute);
    }
}

proof fn provider_finality_identifier_limits() {
    assert(!provider_finality_identifier_rule(seq![])) by (compute);
    provider_finality_ascii_length(1);
    provider_finality_ascii_length(512);
    provider_finality_ascii_length(513);
    assert(provider_finality_identifier_rule(Seq::new(1, |_: int| 'x')));
    assert(provider_finality_identifier_rule(Seq::new(512, |_: int| 'x')));
    assert(!provider_finality_identifier_rule(Seq::new(513, |_: int| 'x')));
}

proof fn provider_finality_identifier_examples() {
    assert(vstd::utf8::encode_utf8(seq!['x', ' ', 'y']).len() == 3) by (compute);
    assert(provider_finality_identifier_rule(seq!['x', ' ', 'y']));
    assert(!provider_finality_identifier_rule(seq![' ', 'x']));
    assert(!provider_finality_identifier_rule(seq!['x', ' ']));
    assert(!provider_finality_identifier_rule(seq!['\u{a0}', 'x']));
    assert(!provider_finality_identifier_rule(seq!['x', '\u{3000}']));
    assert(!provider_finality_identifier_rule(seq!['x', '\0', 'y']));
    assert(!provider_finality_identifier_rule(seq!['x', '\u{1f}', 'y']));
    assert(!provider_finality_identifier_rule(seq!['x', '\u{7f}', 'y']));
    assert(!provider_finality_identifier_rule(seq!['x', '\u{9f}', 'y']));
    assert(vstd::utf8::encode_utf8(seq!['~', '\u{a0}', 'é']).len() == 5) by (compute);
    assert(provider_finality_identifier_rule(seq!['~', '\u{a0}', 'é']));
}

proof fn provider_finality_digest_examples() {
    let full = Seq::new(64, |_: int| b'9');
    assert(provider_finality_digest_rule(full));
    assert(!provider_finality_digest_rule(full.drop_last()));
    assert(!provider_finality_digest_rule(full.push(b'a')));
    assert(!provider_finality_digest_rule(seq![]));
    assert(provider_finality_digest_rule(full.update(0, b'0').update(32, b'a').update(63, b'f')));

    let below = full.update(0, b'/');
    assert(below[0] == b'/');
    assert(!provider_finality_digest_rule(below));
    let gap = full.update(32, b':');
    assert(gap[32] == b':');
    assert(!provider_finality_digest_rule(gap));
    let upper = full.update(32, b'A');
    assert(upper[32] == b'A');
    assert(!provider_finality_digest_rule(upper));
    let before_a = full.update(63, 96u8);
    assert(before_a[63] == 96u8);
    assert(!provider_finality_digest_rule(before_a));
    let above = full.update(63, b'g');
    assert(above[63] == b'g');
    assert(!provider_finality_digest_rule(above));
    let utf8 = full.update(62, 0xc3u8).update(63, 0xa9u8);
    assert(utf8[62] == 0xc3u8);
    assert(!provider_finality_digest_rule(utf8));
}

}

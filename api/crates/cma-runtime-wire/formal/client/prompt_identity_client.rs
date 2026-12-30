use cma_runtime_wire::prompt_identity::{
    prompt_identity_ascii_grammar, prompt_identity_text, prompt_identity_view_rule, PromptIdentity,
};

verus! {

pub fn check_prompt_identity_parse_grammar(input: &str) {
    let parsed = PromptIdentity::parse(input);
    let ghost bytes = input.spec_bytes();
    let ghost prefix = "cma-prompt-v1-".spec_bytes();
    let ghost bad_byte = exists |i: int| 0 <= i < bytes.len() && {
        let byte = #[trigger] bytes[i];
        if i < prefix.len() {
            byte != prefix[i]
        } else {
            byte < b'0' || b'9' < byte < b'A' || b'F' < byte < b'a' || b'f' < byte
        }
    };
    let ghost expected = bytes.len() == prefix.len() + 64 && !bad_byte;
    assert(match parsed { Some(ref identity) => expected && prompt_identity_text(identity) == input@, None => !expected }); // checks prompt_identity_parse_rule with check_prompt_identity_parse_grammar in prompt_identity::parse_keeps_exact_prompt_grammar
}

pub fn check_prompt_identity_borrowed_text(input: &str) {
    if let Some(identity) = PromptIdentity::parse(input) {
        let view = identity.as_str();
        assert(view@ == input@); // checks prompt_identity_view_rule with check_prompt_identity_borrowed_text in prompt_identity::as_str_keeps_owned_mixed_case_text
    }
}

proof fn prompt_identity_grammar_literals() {
    reveal_strlit("cma-prompt-v1-");
    let prefix = "cma-prompt-v1-".spec_bytes();
    let digest = Seq::new(64, |i: int| if i == 0 { b'0' } else if i == 63 { b'F' } else { b'a' });
    let whole = prefix + digest;
    assert(whole.len() == prefix.len() + 64);
    assert forall |i: int| 0 <= i < whole.len() implies
        (if i < prefix.len() {
            (#[trigger] whole[i]) == prefix[i]
        } else {
            b'0' <= whole[i] <= b'9' || b'A' <= whole[i] <= b'F' || b'a' <= whole[i] <= b'f'
        }) by {
        if i >= prefix.len() {
            assert(whole[i] == digest[i - prefix.len()]);
        }
    }
    assert(prompt_identity_ascii_grammar(whole));
    assert(!prompt_identity_ascii_grammar(whole.drop_last()));
    assert(!prompt_identity_ascii_grammar(whole.push(b'0')));

    let wrong_prefix = whole.update(0, if prefix[0] == b'C' { b'c' } else { b'C' });
    assert(wrong_prefix[0] != prefix[0]);
    assert(!prompt_identity_ascii_grammar(wrong_prefix));
    let after_uppercase = whole.update(whole.len() - 1, b'G');
    assert(after_uppercase[whole.len() - 1] == b'G');
    assert(!prompt_identity_ascii_grammar(after_uppercase));
    let utf8 = whole.update(whole.len() - 2, 0xc3u8).update(whole.len() - 1, 0xa9u8);
    assert(utf8[whole.len() - 1] == 0xa9u8);
    assert(!prompt_identity_ascii_grammar(utf8));
}

proof fn prompt_identity_view_literals() {
    assert(prompt_identity_view_rule(seq!['A', 'f'], seq!['A', 'f']));
    assert(!prompt_identity_view_rule(seq!['A', 'f'], seq!['a', 'f']));
    assert(!prompt_identity_view_rule(seq!['A', 'f'], seq!['f', 'A']));
}

}

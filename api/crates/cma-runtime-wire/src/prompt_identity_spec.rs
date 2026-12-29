use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub closed spec fn prompt_identity_text(identity: &PromptIdentity) -> Seq<char> {
    identity.0@
}

pub open spec fn prompt_identity_view_rule(stored: Seq<char>, output: Seq<char>) -> bool {
    output == stored
}

pub open spec fn prompt_identity_ascii_hex(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f' || b'A' <= byte <= b'F'
}

pub open spec fn prompt_identity_ascii_grammar(bytes: Seq<u8>) -> bool {
    let prefix = "cma-prompt-v1-".spec_bytes();
    &&& bytes.len() == prefix.len() + 64
    &&& forall |i: int| 0 <= i < bytes.len() ==> {
        let byte = #[trigger] bytes[i];
        if i < prefix.len() { byte == prefix[i] } else { prompt_identity_ascii_hex(byte) }
    }
}

pub open spec fn prompt_identity_parse_rule(input: &str, parsed: Option<PromptIdentity>) -> bool {
    let accepted = prompt_identity_ascii_grammar(input.spec_bytes());
    match parsed {
        Some(identity) => accepted && prompt_identity_text(&identity) == input@,
        None => !accepted,
    }
}

}

use cma_conversation_types::sandbox::agent_io::checked::{
    replay_principal_allowed, replay_principal_text,
};
use cma_conversation_types::sandbox::agent_io::AgentAuthorizationRevision;

verus! {

pub fn check_replay_principal_text(principal: Option<&str>) {
    let accepted = replay_principal_allowed(principal);
    let ghost expected = match principal {
        None => true,
        Some(value) => 1 <= value.spec_bytes().len() < 257 && (
            forall|i: int| 0 <= i < value@.len() ==> {
                let scalar = #[trigger] value@[i];
                let code = scalar as u32;
                code >= 0x20 && (code <= 0x7e || code >= 0xa0) && !scalar.is_whitespace()
            }
        ),
    };
    assert(accepted == expected); // checks replay_principal_text with check_replay_principal_text in boundary::scopes::principal_accepts_absence_and_one_to_256_clean_utf8_bytes
}

proof fn replay_principal_literal_text() {
    reveal_strlit("");
    reveal_strlit("A");
    reveal_strlit("\u{007f}");
    reveal_strlit("\u{3000}");
    reveal_strlit("\u{200b}");
    assert(replay_principal_text(None, true));
    assert(!replay_principal_text(None, false));
    assert(replay_principal_text(Some(""), false));
    assert("A"@ =~= seq!['A']);
    assert(encode_utf8(seq!['A']).len() == 1) by (compute);
    assert(replay_principal_text(Some("A"), true));
    assert(replay_principal_text(Some("\u{007f}"), false));
    assert(replay_principal_text(Some("\u{3000}"), false));
    assert("\u{200b}"@ =~= seq!['\u{200b}']);
    assert(encode_utf8(seq!['\u{200b}']).len() == 3) by (compute);
    assert(replay_principal_text(Some("\u{200b}"), true));
}

proof fn replay_principal_byte_edges(text: &str)
    requires forall|i: int| 0 <= i < text@.len() ==> (#[trigger] text@[i]) == 'A',
{
    assert(text.spec_bytes().len() == 256 ==> replay_principal_text(Some(text), true));
    assert(text.spec_bytes().len() == 257 ==> replay_principal_text(Some(text), false));
}

pub fn check_replay_revision_result() {
    let absent = AgentAuthorizationRevision {
        authority_id: String::new(), policy_revision: 0, grant_revision: None,
        replay_principal: None,
    };
    let empty = AgentAuthorizationRevision {
        authority_id: String::new(), policy_revision: 0, grant_revision: None,
        replay_principal: Some(String::new()),
    };
    let accepted_absent = absent.valid_replay_principal();
    let accepted_empty = empty.valid_replay_principal();
    assert(accepted_absent && !accepted_empty); // checks replay_revision_result with check_replay_revision_result in boundary::scopes::principal_accepts_absence_and_one_to_256_clean_utf8_bytes
}

}

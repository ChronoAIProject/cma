use cma_conversation_service::receipt_rules::*;
use cma_conversation_types::sandbox::agent_io::AgentAuthorizationRevision;
use cma_conversation_types::sandbox::AgentOperationKind;
use cma_types::{SubjectId, resource_access::{CredentialSource, ResourceActor, ResourceOwner}};
use vstd::prelude::*;

verus! {

pub fn receipt_window_preserves_deadline_priority_and_the_original_answer() {
    let both = control_receipt_window(Some(0), 0, Ok::<u64, ()>(41));
    let deadline = control_receipt_window(Some(12), 0, Ok::<u64, ()>(41));
    let timeout = control_receipt_window(None, 13, Err::<u64, ()>(()));
    let in_time = control_receipt_window(Some(12), 13, Ok::<u64, ()>(41));
    let ghost exact = in_time matches ControlReceiptWindow::InTime(answer) && answer == 41;
    assert(both is CredentialExpired && deadline is DeadlineElapsed && timeout is DeadlineElapsed && exact); // checks control_receipt_window_rule with receipt_rules_client::receipt_window_preserves_deadline_priority_and_the_original_answer in receipt_rules::receipt_window_preserves_deadline_priority_and_the_original_answer
}

pub fn targeted_receipt_requires_interrupt() {
    let interrupt = control_receipt_command(AgentOperationKind::Interrupt);
    let steer = control_receipt_command(AgentOperationKind::Steer);
    assert(interrupt && !steer); // checks control_receipt_command_rule with receipt_rules_client::targeted_receipt_requires_interrupt in receipt_rules::targeted_receipt_requires_interrupt
}

pub fn independent_receipts_check_the_resource_first() {
    let actor = ResourceActor::Human { subject: SubjectId("a".to_owned()) };
    proof {
        reveal_strlit("a");
        assert("a"@[0] == 'a');
        assert(!('a').is_whitespace());
        assert(cma_types::resource_access::ordinary_subject_spec(&actor) is Some) by {
            assert(0 <= 0 < "a"@.len());
        }
    }
    let independent = control_receipt_credential(true, &actor, &CredentialSource::<u64>::Independent { expires_at: Some(9) });
    let binding = control_receipt_credential(true, &actor, &CredentialSource::<u64>::Binding);
    let retained = control_receipt_credential(true, &actor, &CredentialSource::<u64>::Retained);
    let delegated = control_receipt_credential(true, &actor, &CredentialSource::<u64>::Delegated { grant_digest: [0; 32] });
    let read_only = control_receipt_credential(true, &actor, &CredentialSource::<u64>::RequestBoundRead { expires_at: 9 });
    let invalid = control_receipt_credential(false, &actor, &CredentialSource::<u64>::Independent { expires_at: Some(9) });
    assert(invalid is Refused && independent is ResourceFirst && binding is Refused && retained is AuthorityFirst && delegated is AuthorityFirst && read_only is Refused); // checks control_receipt_credential_rule with receipt_rules_client::independent_receipts_check_the_resource_first in receipt_rules::independent_receipts_check_the_resource_first
}


pub fn receipt_key_requires_its_original_digest_in_the_same_scope() {
    proof { reveal_strlit("scope"); reveal_strlit("requested"); reveal_strlit("changed"); }
    let wrong = control_receipt_key(
        ControlReceiptKey { scope: "scope", digest: "changed" },
        ControlReceiptKey { scope: "scope", digest: "requested" },
    );
    let same = control_receipt_key(
        ControlReceiptKey { scope: "scope", digest: "requested" },
        ControlReceiptKey { scope: "scope", digest: "requested" },
    );
    assert(same && !wrong); // checks control_receipt_key_rule with receipt_rules_client::receipt_key_requires_its_original_digest_in_the_same_scope in receipt_rules::receipt_key_requires_its_original_digest_in_the_same_scope
}

pub fn retained_actor_cannot_borrow_the_receipt_of_another_incarnation(
    subject: SubjectId, actor: &ResourceActor,
) {
    proof { reveal_strlit("agent"); reveal_strlit("earlier"); reveal_strlit("later"); }
    let owner = ResourceOwner::Person { subject };
    let allowed = control_receipt_identity(
        ControlReceiptIdentity { owner: &owner, actor, agent: "agent", created: "earlier" },
        ControlReceiptIdentity { owner: &owner, actor, agent: "agent", created: "later" },
    );
    assert(!allowed); // checks control_receipt_identity_rule with receipt_rules_client::retained_actor_cannot_borrow_the_receipt_of_another_incarnation in receipt_rules::retained_actor_cannot_borrow_the_receipt_of_another_incarnation
}

pub fn retained_authority_requires_the_original_replay_principal() {
    let original = AgentAuthorizationRevision {
        authority_id: "power".to_owned(), policy_revision: 5, grant_revision: None,
        replay_principal: None,
    };
    let changed = AgentAuthorizationRevision {
        authority_id: "power".to_owned(), policy_revision: 5, grant_revision: None,
        replay_principal: Some("other".to_owned()),
    };
    let exact = control_receipt_authority(&original, &original);
    let current = control_receipt_authority(&original, &changed);
    assert(exact && !current); // checks control_receipt_authority_rule with receipt_rules_client::retained_authority_requires_the_original_replay_principal in receipt_rules::retained_authority_requires_the_original_replay_principal
}

}

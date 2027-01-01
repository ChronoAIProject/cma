use cma_core_store::sandbox_custody_validation::ReviveCredentialCheck;
use cma_core_store::sandbox_transactions::image_update_reopen_rules::{
    first_update_agent, reopened_credential_kept, reopened_credential_ready, reopened_credential_rule, update_attachment_admitted, ReopeningUpdate,
};
use cma_core_store::sandbox_transactions::revive_publication::rules::{AnsweredAgent, ReopenedAgent};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {
    pub fn the_first_exact_agent_wins(id: &str, other: &str)
        requires id@ != other@,
    {
        let repeated = first_update_agent(&[other, id, id], id);
        let missing = first_update_agent(&[other], id);
        let empty = first_update_agent(&[], id);
        assert(repeated == Some(1usize) && missing is None && empty is None); // checks first_update_agent_rule with image_update_reopen_client::the_first_exact_agent_wins in image_update_reopen::the_first_exact_agent_wins
    }

    pub fn only_the_held_agent_of_this_update_is_attached(name: &str, other: &str, sent: &str)
        requires other@ != name@, sent@ != ""@,
    {
        let update = ReopeningUpdate { held_kind: MajorOpKind::UpdateSandboxImage, held_operation: name, operation: name, fence: 8 };
        let paused = ReopeningUpdate { held_kind: MajorOpKind::PauseSandbox, held_operation: name, operation: name, fence: 8 };
        let later = ReopeningUpdate { held_kind: MajorOpKind::UpdateSandboxImage, held_operation: name, operation: other, fence: 8 };
        let answer = AnsweredAgent { agent: name, runtime: name, boot: name, fence: 8, operation: sent, conversation: name };
        let early = AnsweredAgent { agent: name, runtime: name, boot: name, fence: 7, operation: sent, conversation: name };
        let reopened = ReopenedAgent { agent: name, status: AgentStatus::Ready, conversation: Some(name), conversation_generation: Some(5), runtime: name, boot: Some(name) };
        let own = update_attachment_admitted(update, (name, name), (name, name), answer, reopened, 5);
        let parked = update_attachment_admitted(paused, (name, name), (name, name), answer, reopened, 5);
        let replaced = update_attachment_admitted(later, (name, name), (name, name), answer, reopened, 5);
        let stale = update_attachment_admitted(update, (name, name), (name, name), early, reopened, 5);
        let foreign = update_attachment_admitted(update, (other, name), (name, name), answer, reopened, 5);
        let counted = update_attachment_admitted(update, (name, name), (name, name), answer, reopened, 6);
        assert(own && !parked && !replaced && !stale && !foreign && !counted); // checks update_attachment_rule with image_update_reopen_client::only_the_held_agent_of_this_update_is_attached in image_update_reopen::a_reopened_agent_needs_the_proof_of_its_update
    }

    pub fn a_reopened_sandbox_keeps_its_credential(name: &str, other: &str)
        requires other@ != name@,
    {
        let held = |check: ReviveCredentialCheck| -> (result: bool) ensures result { true };
        let moved = |check: ReviveCredentialCheck| -> (result: bool) ensures result == !(check is NextAuthority) { !matches!(check, ReviveCredentialCheck::NextAuthority) };
        let same = || -> (result: bool) ensures result { true };
        let changed = || -> (result: bool) ensures !result { false };
        let kept = reopened_credential_kept((name, name), (name, name), held, same, None::<u8>);
        let foreign = reopened_credential_kept((other, name), (name, name), held, same, None::<u8>);
        let named = reopened_credential_kept((name, name), (name, name), moved, same, None::<u8>);
        let replaced = reopened_credential_kept((name, name), (name, name), held, changed, None::<u8>);
        let waiting = reopened_credential_kept((name, name), (name, name), held, same, Some(1u8));
        assert(kept && !foreign && !named && !replaced && !waiting); // checks reopened_credential_rule with image_update_reopen_client::a_reopened_sandbox_keeps_its_credential in image_update_reopen::a_reopened_sandbox_keeps_its_credential
    }

    /// The same inputs have one answer.
    proof fn reopened_credential_kept_has_one_answer<A, Call2: Fn(ReviveCredentialCheck) -> bool, Call3: FnOnce() -> bool>(
        stored: (&str, &str), expected: (&str, &str), custody: Call2, unchanged: Call3, pending: Option<A>, one: bool, other: bool,
    )
        requires
            reopened_credential_ready(stored, expected, custody, unchanged),
            reopened_credential_rule(stored, expected, custody, unchanged, pending, one),
            reopened_credential_rule(stored, expected, custody, unchanged, pending, other),
        ensures
            one == other,
    {
    }
}

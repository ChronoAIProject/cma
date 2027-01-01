use cma_sandbox_ops::outbox_pool_rollback_rules::*;
use cma_types::{CompensationDebtKind, OutboxStatus};
use vstd::prelude::*;

verus! {

pub fn check_rollback_guard_route_rule() {
    let dead = rollback_guard_route(OutboxStatus::DeadLetter);
    assert(dead is Pending); // checks rollback_guard_route_rule with outbox_pool_rollback_client::check_rollback_guard_route_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let guard = rollback_guard_route(OutboxStatus::GuardPending);
    assert(guard is Activate);
}

pub fn check_rollback_original_evidence_rule(receipt: &str)
    requires receipt@.len() > 0, receipt@ != "pool_claim_adopted"@,
{
    let adopted = rollback_original_evidence("pool_claim_adopted");
    assert(adopted is None); // checks rollback_original_evidence_rule with outbox_pool_rollback_client::check_rollback_original_evidence_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    proof { reveal_strlit(""); }
    let absent = rollback_original_evidence("");
    assert(absent is None);
    let original = rollback_original_evidence(receipt);
    assert(original matches Some(text) && text@ == receipt@);
}

pub fn check_rollback_guard_sandbox_rule() {
    let wrong = rollback_guard_sandbox(CompensationDebtKind::PoolClaimCleanup, "other", "sandbox");
    assert(!wrong); // checks rollback_guard_sandbox_rule with outbox_pool_rollback_client::check_rollback_guard_sandbox_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let exact = rollback_guard_sandbox(CompensationDebtKind::PoolClaimCleanup, "sandbox", "sandbox");
    assert(exact);
}

pub fn check_rollback_guard_claim_rule() {
    let stored = RollbackGuardClaim { key: "key", name: "original" };
    let other = RollbackGuardClaim { key: "key", name: "different" };
    let mismatched = rollback_guard_claim(stored, other);
    assert(!mismatched); // checks rollback_guard_claim_rule with outbox_pool_rollback_client::check_rollback_guard_claim_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let exact = rollback_guard_claim(stored, stored);
    assert(exact);
}

pub fn check_rollback_post_executing_rule() {
    proof { reveal_strlit("original"); reveal_strlit("other"); }
    let lease = RollbackLeaseObservation { phase: Some("executing"), operation: Some("other"), admitted_fence: Some(7), write_fence: Some(9) };
    let foreign = rollback_post_executing(Some("provisioning"), Some(lease), RollbackPostOrigin { operation: Some("original"), fence: Some(7) });
    assert(!foreign); // checks rollback_post_executing_rule with outbox_pool_rollback_client::check_rollback_post_executing_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let valid = rollback_post_executing(Some("provisioning"), Some(lease), RollbackPostOrigin { operation: Some("other"), fence: Some(9) });
    assert(valid);
}

pub fn check_rollback_unsent_journal_rule() {
    proof { reveal_strlit("original"); }
    let claim = RollbackClaimIdentity { debt_key: "debt", claim_key: "key", pool: "pool", normalized_claim: "claim-name" };
    let guard = RollbackJournalGuard { identity: claim, operation: "original", fence: 7 };
    let original = RollbackPostOrigin { operation: Some("original"), fence: Some(7) };
    let invalid = RollbackDispatchObservation { version: Some(2), origin: original };
    let newer = rollback_unsent_journal(claim, original, Some(guard), Some(invalid));
    assert(!newer); // checks rollback_unsent_journal_rule with outbox_pool_rollback_client::check_rollback_unsent_journal_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let matching = rollback_unsent_journal(claim, original, Some(guard),
        Some(RollbackDispatchObservation { version: Some(1), origin: original }));
    assert(matching);
}

pub fn check_pool_checkpoint_fields_rule(claim: &str, sandbox: &str, pvc: &str) {
    let list = pool_checkpoint_fields(PoolCheckpointFields { claim_uid: Some(claim), sandbox_name: Some(sandbox), sandbox_uid: None, pvc_uid: Some(pvc) });
    assert(list@ =~= seq![("payload.claim_uid", claim), ("payload.last_known_sandbox_name", sandbox), ("payload.last_known_pvc_uid", pvc)]); // checks pool_checkpoint_fields_rule with outbox_pool_rollback_client::check_pool_checkpoint_fields_rule in outbox_pool_rollback::rollback_checkpoint_keeps_order
    let empty = pool_checkpoint_fields(PoolCheckpointFields { claim_uid: None, sandbox_name: None, sandbox_uid: None, pvc_uid: None });
    assert(empty@.len() == 0);
}

pub fn check_rollback_checkpoint_required_rule() {
    let empty = rollback_checkpoint_required(0);
    assert(!empty); // checks rollback_checkpoint_required_rule with outbox_pool_rollback_client::check_rollback_checkpoint_required_rule in outbox_pool_rollback::rollback_checkpoint_keeps_order
    let present = rollback_checkpoint_required(1);
    assert(present);
}

pub fn check_rollback_checkpoint_uid_rule() {
    let foreign = rollback_checkpoint_uid(Some("saved"), Some("foreign"));
    assert(!foreign); // checks rollback_checkpoint_uid_rule with outbox_pool_rollback_client::check_rollback_checkpoint_uid_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let exact = rollback_checkpoint_uid(Some("saved"), Some("saved"));
    assert(exact);
}

pub fn check_rollback_journal_match_rule() {
    let multiple = rollback_journal_match(2);
    assert(!multiple); // checks rollback_journal_match_rule with outbox_pool_rollback_client::check_rollback_journal_match_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let exact = rollback_journal_match(1);
    assert(exact);
}

pub fn check_rollback_debt_kind_rule() {
    let foreign = rollback_debt_kind(CompensationDebtKind::HomeStorageRelease);
    assert(!foreign); // checks rollback_debt_kind_rule with outbox_pool_rollback_client::check_rollback_debt_kind_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let pool = rollback_debt_kind(CompensationDebtKind::PoolClaimCleanup);
    assert(pool);
}

pub fn check_rollback_settlement_key_rule() {
    let foreign = rollback_settlement_key("foreign", "saved");
    assert(!foreign); // checks rollback_settlement_key_rule with outbox_pool_rollback_client::check_rollback_settlement_key_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let exact = rollback_settlement_key("saved", "saved");
    assert(exact);
}

pub fn check_rollback_nonempty_uid_rule(uid: &str)
    requires uid@.len() > 0,
{
    proof { reveal_strlit(""); }
    let empty = rollback_nonempty_uid(Some(""));
    assert(empty is None); // checks rollback_nonempty_uid_rule with outbox_pool_rollback_client::check_rollback_nonempty_uid_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let original = rollback_nonempty_uid(Some(uid));
    assert(original == Some(uid));
}

pub fn check_rollback_evidence_uid_rule(evidence: &[u8], claim: &[u8], foreign: &[u8])
    requires
        evidence@ =~= b"k8s-claim-absent:"@ + seq![b'c'] + b":uid:"@ + seq![b'i'],
        claim@ =~= seq![b'c'],
        foreign@ =~= seq![b'z'],
{
    proof {
        assert(evidence@.take(17) =~= b"k8s-claim-absent:"@);
        assert(evidence@.skip(17).take(1) =~= claim@);
        assert(evidence@.skip(18).take(5) =~= b":uid:"@);
        assert(evidence@.skip(17)[0] != foreign@[0]);
    }
    let wrong_claim = rollback_evidence_uid(evidence, foreign);
    assert(wrong_claim is None); // checks rollback_evidence_uid_rule with outbox_pool_rollback_client::check_rollback_evidence_uid_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let exact_claim = rollback_evidence_uid(evidence, claim);
    assert(exact_claim == Some(23));
    let empty_uid = rollback_evidence_uid(b"k8s-claim-absent:claim:uid:", b"claim");
    assert(empty_uid is None);
}

pub fn check_rollback_activation_commit_rule() {
    let current_pending = rollback_activation_commit(&RollbackClaimGuardState::Pending);
    assert(!current_pending); // checks rollback_activation_commit_rule with outbox_pool_rollback_client::check_rollback_activation_commit_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let activated = rollback_activation_commit(&RollbackClaimGuardState::ActivatedPending);
    assert(activated);
    let stale = rollback_activation_commit(&RollbackClaimGuardState::NotCurrent);
    assert(!stale);
}

pub fn check_rollback_parent_required_rule() {
    let refill = rollback_parent_required(true);
    assert(!refill); // checks rollback_parent_required_rule with outbox_pool_rollback_client::check_rollback_parent_required_rule in outbox_pool_rollback::rollback_guard_and_journal_preserve_original_custody
    let normal = rollback_parent_required(false);
    assert(normal);
}

}

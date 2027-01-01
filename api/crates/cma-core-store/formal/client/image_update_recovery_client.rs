use cma_core_store::sandbox_transactions::image_update_recovery_rules::{
    anchor_rollback_deadline_ms, quiescence_admitted, returns_image, unpublished_claim, unpublished_source_admitted,
    QuiescenceOperation, RecordedClaim, UnpublishedSource,
};
use cma_operation_runner::fenced_timeout::{ProviderObjectVersion, QuiescenceTarget};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
use cma_core_store::sandbox_transactions::image_update_recovery_rules::unpublished_source_rule;
use vstd::prelude::*;

verus! {
    pub fn only_the_named_update_ends_its_source(sandbox: &str, other: &str)
        requires sandbox@ != other@,
    {
        let update = QuiescenceOperation { kind: MajorOpKind::UpdateSandboxImage, phase: OpExecPhase::Executing, sandbox_id: sandbox, origin_fence: 5 };
        let back = QuiescenceOperation { kind: MajorOpKind::UpdateSandboxImage, phase: OpExecPhase::FencingRollback, sandbox_id: sandbox, origin_fence: 5 };
        let revive = QuiescenceOperation { kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::Executing, sandbox_id: sandbox, origin_fence: 5 };
        let own = quiescence_admitted(&update, sandbox, Some(5));
        let foreign = quiescence_admitted(&update, other, Some(5));
        let later = quiescence_admitted(&update, sandbox, Some(6));
        let released = quiescence_admitted(&update, sandbox, None);
        let returning = quiescence_admitted(&back, sandbox, Some(5));
        let kind = quiescence_admitted(&revive, sandbox, Some(5));
        assert(own && !foreign && !later && !released && !returning && !kind); // checks quiescence_admitted_rule with image_update_recovery_client::only_the_named_update_ends_its_source in image_update_recovery::only_the_named_update_ends_its_source
    }

    pub fn only_an_uncontrolled_claim_is_open(id: String, held: ProviderObjectVersion, sandbox: &str, other: &str)
        requires id@ == sandbox@, sandbox@ != other@,
    {
        let target = QuiescenceTarget::Allocation { allocation_id: id, claim: Some(held), controller: None };
        let own = unpublished_claim(MajorOpKind::UpdateSandboxImage, &target, sandbox);
        let foreign = unpublished_claim(MajorOpKind::UpdateSandboxImage, &target, other);
        let revive = unpublished_claim(MajorOpKind::ReviveSandbox, &target, sandbox);
        assert(own is Some && *own->0 == held && foreign is None && revive is None); // checks unpublished_claim_rule with image_update_recovery_client::only_an_uncontrolled_claim_is_open in image_update_recovery::only_an_uncontrolled_claim_is_open
    }

    pub fn an_unpublished_source_needs_one_claim(claim: &ProviderObjectVersion, uid: &str, version: &str, other: &str)
        requires claim.uid@ == uid@, claim.resource_version@ == version@, uid@ != ""@, version@ != ""@, other@ != uid@,
    {
        let yes = || -> (yes: bool) ensures yes { true };
        let no = || -> (yes: bool) ensures !yes { false };
        let same = |a: &u64, b: &u64| -> (same: bool) ensures same == (*a == *b) { *a == *b };
        let source = UnpublishedSource {
            recovery_operation: "update", has_runtime: false, claim_version: version,
            claim: RecordedClaim { uid, request: &1u64, name: "claim", sandbox_name: None },
            authority: RecordedClaim { uid, request: &1u64, name: "claim", sandbox_name: None },
        };
        let running = UnpublishedSource {
            recovery_operation: "update", has_runtime: true, claim_version: version,
            claim: RecordedClaim { uid, request: &1u64, name: "claim", sandbox_name: None },
            authority: RecordedClaim { uid, request: &1u64, name: "claim", sandbox_name: None },
        };
        let replaced = UnpublishedSource {
            recovery_operation: "update", has_runtime: false, claim_version: version,
            claim: RecordedClaim { uid, request: &1u64, name: "claim", sandbox_name: None },
            authority: RecordedClaim { uid: other, request: &1u64, name: "claim", sandbox_name: None },
        };
        let requested = UnpublishedSource {
            recovery_operation: "update", has_runtime: false, claim_version: version,
            claim: RecordedClaim { uid, request: &1u64, name: "claim", sandbox_name: None },
            authority: RecordedClaim { uid, request: &2u64, name: "claim", sandbox_name: None },
        };
        let open = unpublished_source_admitted(Some(&source), "update", claim, yes, yes, same, yes);
        let missing = unpublished_source_admitted(None::<&UnpublishedSource<'_, u64>>, "update", claim, yes, yes, same, yes);
        let started = unpublished_source_admitted(Some(&running), "update", claim, yes, yes, same, yes);
        let foreign = unpublished_source_admitted(Some(&replaced), "update", claim, yes, yes, same, yes);
        let request = unpublished_source_admitted(Some(&requested), "update", claim, yes, yes, same, yes);
        let invalid = unpublished_source_admitted(Some(&source), "update", claim, no, yes, same, yes);
        let changed = unpublished_source_admitted(Some(&source), "update", claim, yes, no, same, yes);
        let moved = unpublished_source_admitted(Some(&source), "update", claim, yes, yes, same, no);
        assert(open && !missing && !started && !foreign && !request && !invalid && !changed && !moved); // checks unpublished_source_rule with image_update_recovery_client::an_unpublished_source_needs_one_claim in image_update_recovery::an_unpublished_source_needs_one_claim
    }

    pub fn only_a_rollback_returns_the_image() {
        let back = returns_image(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback);
        let forward = returns_image(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing);
        let revive = returns_image(MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback);
        assert(back && !forward && !revive); // checks returns_image_rule with image_update_recovery_client::only_a_rollback_returns_the_image in image_update_recovery::only_a_rollback_returns_the_image
    }

    pub fn a_return_ends_before_its_update() {
        let prompt = anchor_rollback_deadline_ms(1_010_000, 1_120_000);
        let late = anchor_rollback_deadline_ms(1_080_000, 1_120_000);
        let short = anchor_rollback_deadline_ms(1, 15_000);
        let unread = anchor_rollback_deadline_ms(0, 1_120_000);
        let ended = anchor_rollback_deadline_ms(1_010_000, 0);
        assert(prompt == Some(1_070_000i64) && late == Some(1_105_000i64) && short == Some(1i64) && unread is None && ended is None); // checks anchor_deadline_rule with image_update_recovery_client::a_return_ends_before_its_update in image_update_recovery::a_return_ends_before_its_update
    }

    proof fn unpublished_source_admitted_has_one_answer<R, V: FnOnce() -> bool, K: FnOnce() -> bool, Q: FnOnce(&R, &R) -> bool, H: FnOnce() -> bool>(
        source: Option<&UnpublishedSource<'_, R>>, operation_id: &str, claim: &ProviderObjectVersion, valid: V, keeps_original: K, same_request: Q, same_home: H,
        one: bool, other: bool,
    )
        requires
            cma_core_store::rules::answers_one_result(valid),
            cma_core_store::rules::answers_one_result(keeps_original),
            cma_core_store::rules::answers_one_result(same_home),
            source matches Some(held) ==> cma_core_store::rules::answers_one_result_for(same_request, held.claim.request, held.authority.request),
            unpublished_source_rule(source, operation_id, claim, valid, keeps_original, same_request, same_home, one),
            unpublished_source_rule(source, operation_id, claim, valid, keeps_original, same_request, same_home, other),
        ensures
            one == other,
    {
    }
}

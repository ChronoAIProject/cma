use cma_core_store::sandbox_transactions::image_update_recovery_rules::{
    anchor_rollback_deadline_ms, image_return_admitted, one_comparison, one_late, quiescence_admitted, return_with_original, returns_image, unpublished_claim, unpublished_source_admitted,
    QuiescenceOperation, RecordedClaim, ReturnRefusal, UnpublishedSource,
};
use cma_operation_runner::fenced_timeout::{ProviderObjectVersion, QuiescenceTarget};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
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

    pub fn an_unpublished_source_needs_one_claim<R, V: Copy + FnOnce() -> bool, K: Copy + FnOnce() -> bool, S: Copy + FnOnce(&R, &R) -> bool, H: Copy + FnOnce() -> bool>(
        held: &ProviderObjectVersion, uid: &str, version: &str, other: &str, request: &R, changed: &R, valid: V, kept: K, same: S, home: H,
        is_valid: bool, keeps: bool, owns_home: bool,
    )
        requires
            held.uid@ == uid@, held.resource_version@ == version@, uid@ != ""@, version@ != ""@, other@ != uid@,
            valid.requires(()), one_late(valid), valid.ensures((), is_valid), kept.requires(()), one_late(kept), kept.ensures((), keeps),
            home.requires(()), one_late(home), home.ensures((), owns_home),
            same.requires((request, request)), one_comparison(same, request, request), same.ensures((request, request), true),
            same.requires((request, changed)), one_comparison(same, request, changed), same.ensures((request, changed), false),
    {
        let claim = RecordedClaim { uid, request, name: "claim", sandbox_name: None };
        let source = UnpublishedSource {
            recovery_operation: "update", has_runtime: false, claim_version: version, claim,
            authority: RecordedClaim { uid, request, name: "claim", sandbox_name: None },
        };
        let running = UnpublishedSource {
            recovery_operation: "update", has_runtime: true, claim_version: version,
            claim: RecordedClaim { uid, request, name: "claim", sandbox_name: None },
            authority: RecordedClaim { uid, request, name: "claim", sandbox_name: None },
        };
        let replaced = UnpublishedSource {
            recovery_operation: "update", has_runtime: false, claim_version: version,
            claim: RecordedClaim { uid, request, name: "claim", sandbox_name: None },
            authority: RecordedClaim { uid: other, request, name: "claim", sandbox_name: None },
        };
        let requested = UnpublishedSource {
            recovery_operation: "update", has_runtime: false, claim_version: version,
            claim: RecordedClaim { uid, request, name: "claim", sandbox_name: None },
            authority: RecordedClaim { uid, request: changed, name: "claim", sandbox_name: None },
        };
        let unread = || -> (yes: bool) requires false, { true };
        let uncompared = |a: &R, b: &R| -> (same: bool) requires false, { true };
        let open = unpublished_source_admitted(Some(&source), "update", held, valid, kept, same, home);
        let missing = unpublished_source_admitted(None::<&UnpublishedSource<'_, R>>, "update", held, unread, unread, uncompared, unread);
        let started = unpublished_source_admitted(Some(&running), "update", held, valid, kept, same, home);
        let foreign = unpublished_source_admitted(Some(&replaced), "update", held, valid, kept, same, home);
        let asked = unpublished_source_admitted(Some(&requested), "update", held, valid, kept, same, home);
        assert(open == (is_valid && keeps && owns_home) && !missing && !started && !foreign && !asked); // checks unpublished_source_rule with image_update_recovery_client::an_unpublished_source_needs_one_claim in image_update_recovery::an_unpublished_source_needs_one_claim
    }

    pub fn a_return_needs_its_original_generation<T, E, L: Copy + FnOnce() -> Result<Option<T>, E>, M: FnOnce() -> Result<Option<T>, E>, B: FnOnce() -> Result<Option<T>, E>, N: FnOnce() -> Result<Option<T>, E>>(
        generation: u64, recorded: L, missing: M, broken: B, unread: N, Ghost(leg): Ghost<T>, Ghost(error): Ghost<E>,
    )
        requires
            recorded.requires(()), one_late(recorded), recorded.ensures((), Ok(Some(leg))),
            missing.requires(()), one_late(missing), missing.ensures((), Ok(None)),
            broken.requires(()), one_late(broken), broken.ensures((), Err(error)),
    {
        let first = return_with_original(Some(0), recorded);
        let named = return_with_original(Some(generation), recorded);
        let unrecorded = return_with_original(Some(generation), missing);
        let failed = return_with_original(Some(generation), broken);
        let lost = return_with_original(None, unread);
        assert(first == Ok::<_, ReturnRefusal<E>>(Some(leg)) && named == Ok::<_, ReturnRefusal<E>>(Some(leg)) && unrecorded == Ok::<Option<T>, ReturnRefusal<E>>(None) && failed == Err::<Option<T>, _>(ReturnRefusal::Unread(error)) && lost == Err::<Option<T>, _>(ReturnRefusal::LostOriginal)); // checks return_original_rule with image_update_recovery_client::a_return_needs_its_original_generation in image_update_recovery::a_return_needs_its_original_generation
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

    pub fn a_return_needs_its_rollback_and_its_ended_target() {
        let update = MajorOpKind::UpdateSandboxImage;
        let admitted = image_return_admitted(update, OpExecPhase::FencingRollback, || -> (ended: bool) ensures ended, { true });
        let running = image_return_admitted(update, OpExecPhase::FencingRollback, || -> (ended: bool) ensures !ended, { false });
        let early = image_return_admitted(update, OpExecPhase::Executing, || -> (ended: bool) ensures ended, { true });
        assert(admitted && !running && !early); // checks image_return_rule with image_update_recovery_client::a_return_needs_its_rollback_and_its_ended_target in image_update_recovery::a_return_needs_its_rollback_and_its_ended_target
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::image_update_recovery_rules::*;

    /// The same inputs have one answer.
    proof fn unpublished_source_admitted_has_one_answer<R, Call3: FnOnce() -> bool, Call4: FnOnce() -> bool, Call5: FnOnce(&R, &R) -> bool, Call6: FnOnce() -> bool>(
        source: Option<&UnpublishedSource<'_, R>>, operation_id: &str, claim: &ProviderObjectVersion, valid: Call3, keeps_original: Call4, same_request: Call5, same_home: Call6, one: bool, other: bool,
    )
        requires
            source is Some ==> valid.requires(()) && one_late(valid) && keeps_original.requires(()) && one_late(keeps_original)
                && same_home.requires(()) && one_late(same_home),
            source matches Some(source) ==> same_request.requires((source.claim.request, source.authority.request))
                && one_comparison(same_request, source.claim.request, source.authority.request),
            unpublished_source_rule(source, operation_id, claim, valid, keeps_original, same_request, same_home, one),
            unpublished_source_rule(source, operation_id, claim, valid, keeps_original, same_request, same_home, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn return_with_original_has_one_answer<T, E, Call1: FnOnce() -> Result<T, E>>(
        original_generation: Option<u64>, read: Call1, one: Result<T, ReturnRefusal<E>>, other: Result<T, ReturnRefusal<E>>,
    )
        requires
            original_generation is Some ==> read.requires(()) && one_late(read),
            return_original_rule(original_generation, read, one),
            return_original_rule(original_generation, read, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn image_return_admitted_has_one_answer<Call2: FnOnce() -> bool>(
        kind: MajorOpKind, phase: OpExecPhase, target_ended: Call2, one: bool, other: bool,
    )
        requires
            image_return_answers(kind, phase, target_ended),
            image_return_rule(kind, phase, target_ended, one),
            image_return_rule(kind, phase, target_ended, other),
        ensures
            one == other,
    {
    }
}

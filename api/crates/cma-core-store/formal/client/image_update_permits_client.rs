use cma_core_store::retained_provider_readback::rules::{PermitAction, ProviderPermit};
use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
use cma_core_store::sandbox_transactions::image_update_permit_rules::{
    later_step_begun, permit_generation, permit_predecessor_matches, permit_step, permit_usable, refresh_later_fields, refresh_step,
    rollback_leg_admitted, one_comparison, one_late, one_result_of, one_text, same_launch, same_target_end, source_generation, target_admitted, target_finality_admitted, AdmittedTarget,
    ExpectedPredecessor, OpenRecovery, PermitStep, PolicyPredecessor, RecoveryQuiet, RefreshStep,
    RollbackGenerations, RollbackLeg, TargetFinality, UpdateOperation,
};
use cma_core_store::sandbox_transactions::phase_write_rules::PhaseResult;
use vstd::prelude::*;

verus! {
    fn target<'a>(operation_id: &'a str, image: &'a str, original: &'a str, runtime: &'a str) -> (target: AdmittedTarget<'a>)
        ensures target.operation_id@ == operation_id@, target.origin_fence == 4, target.generation == 8,
            target.target_image == image, target.original_image@ == original@, target.original_runtime@ == runtime@,
    {
        AdmittedTarget { operation_id, origin_fence: 4, generation: 8, target_image: image, original_image: original, original_runtime: runtime }
    }

    fn end<'a, L>(operation_id: &'a str, suspended: u64, closed: Option<&'a L>) -> (end: TargetFinality<'a, L>)
        ensures end.operation_id@ == operation_id@, end.origin_fence == 4, end.runtime_id@ == "runtime"@,
            end.target_generation == 8, end.suspended_generation == suspended, end.closed_launch == closed,
    {
        TargetFinality { operation_id, origin_fence: 4, runtime_id: "runtime", target_generation: 8, suspended_generation: suspended, closed_launch: closed }
    }

    pub fn only_the_operation_of_the_target_uses_it<F: Copy + FnOnce(&str) -> bool>(
        operation_id: &str, image: &str, mutable: &str, original: &str, other: &str, immutable: F,
    )
        requires
            original@ != other@,
            immutable.requires((image,)), one_result_of(immutable, image), immutable.ensures((image,), true),
            immutable.requires((mutable,)), one_result_of(immutable, mutable), immutable.ensures((mutable,), false),
    {
        let row = target(operation_id, image, original, "runtime");
        let own = UpdateOperation { operation_id, origin_fence: 4, generation: 8 };
        let held = target_admitted(&row, &own, Some(original), immutable);
        let replaced = target_admitted(&row, &own, Some(other), immutable);
        let unrecorded = target_admitted(&row, &own, None, immutable);
        let moving = target_admitted(&target(operation_id, mutable, original, "runtime"), &own, Some(original), immutable);
        let next = target_admitted(&row, &UpdateOperation { operation_id, origin_fence: 4, generation: 9 }, Some(original), immutable);
        let later = target_admitted(&row, &UpdateOperation { operation_id, origin_fence: 5, generation: 8 }, Some(original), immutable);
        assert(held && !replaced && !unrecorded && !moving && !next && !later); // checks target_admitted_rule with image_update_permits_client::only_the_operation_of_the_target_uses_it in image_update_permits::a_target_belongs_to_its_operation
    }

    pub fn a_valid_recovery_names_the_source<V: Copy + FnOnce() -> bool, K: Copy + FnOnce() -> bool>(
        operation_id: &str, other: &str, original: Option<u64>, valid: V, kept: K, is_valid: bool, keeps: bool,
    )
        requires
            operation_id@ != other@,
            valid.requires(()), one_late(valid), valid.ensures((), is_valid), kept.requires(()), one_late(kept), kept.ensures((), keeps),
    {
        let unread = || -> (yes: bool) requires false, { true };
        let settled = source_generation(None, operation_id, original, unread, unread);
        let recovered = source_generation(Some(OpenRecovery { operation_id, source_generation: 6 }), operation_id, original, valid, kept);
        let foreign = source_generation(Some(OpenRecovery { operation_id: other, source_generation: 6 }), operation_id, original, valid, kept);
        assert(settled == original && recovered == (if is_valid && keeps { Some(6u64) } else { None }) && foreign is None); // checks source_generation_rule with image_update_permits_client::a_valid_recovery_names_the_source in image_update_permits::a_recovery_replaces_the_original_generation
    }

    pub fn the_target_ends_only_with_a_closed_launch<L, E, R: Copy + FnOnce() -> Result<Option<L>, E>, S: FnOnce(&L, &L) -> bool>(
        operation_id: &str, launch: &L, recorded: R, same: S, Ghost(row): Ghost<Result<Option<L>, E>>, Ghost(equal): Ghost<bool>,
    )
        requires
            recorded.requires(()), one_late(recorded), recorded.ensures((), row),
            forall|stored: &L| #[trigger] same.requires((stored, launch)), forall|stored: &L| #[trigger] one_comparison(same, stored, launch),
            row matches Ok(Some(stored)) ==> same.ensures((&stored, launch), equal),
    {
        let held = target(operation_id, "target", "original", "runtime");
        let unread = || -> (row: Result<Option<L>, E>) requires false, { Ok(None) };
        let closed = target_finality_admitted(&end(operation_id, 8, Some(launch)), &held, 6, recorded, same);
        let open = target_finality_admitted(&end(operation_id, 8, None), &held, 6, unread, |a: &L, b: &L| -> (same: bool) requires false, { true });
        let untouched = target_finality_admitted(&end(operation_id, 6, None), &held, 6, recorded, |a: &L, b: &L| -> (same: bool) requires false, { true });
        let foreign = target_finality_admitted(&end(operation_id, 7, None), &held, 6, unread, |a: &L, b: &L| -> (same: bool) requires false, { true });
        proof {
            match row { Ok(Some(stored)) => { assert(one_comparison(same, &stored, launch)); } _ => {} }
        }
        assert(closed == match row { Err(error) => Err(error), Ok(None) => Ok::<bool, E>(false), Ok(Some(_)) => Ok(equal) } && open == Ok::<bool, E>(false) && untouched == match row { Err(error) => Err(error), Ok(stored) => Ok::<bool, E>(stored is None) } && foreign == Ok::<bool, E>(false)); // checks target_finality_rule with image_update_permits_client::the_target_ends_only_with_a_closed_launch in image_update_permits::a_target_ends_with_its_closed_launch
    }

    pub fn a_launch_is_the_same_in_every_field(key: &str, runtime: &str, uid: &str, version: &str, other: &str)
        requires other@ != key@, other@ != runtime@, other@ != uid@, other@ != version@,
    {
        let stored = ProviderPermit { operation_id: key, action: PermitAction::Resume, runtime_id: runtime, generation: 8, controller_uid: uid, resource_version: version };
        let again = ProviderPermit { operation_id: key, action: PermitAction::Resume, runtime_id: runtime, generation: 8, controller_uid: uid, resource_version: version };
        let operation = same_launch(&stored, &ProviderPermit { operation_id: other, action: PermitAction::Resume, runtime_id: runtime, generation: 8, controller_uid: uid, resource_version: version });
        let action = same_launch(&stored, &ProviderPermit { operation_id: key, action: PermitAction::Suspend, runtime_id: runtime, generation: 8, controller_uid: uid, resource_version: version });
        let machine = same_launch(&stored, &ProviderPermit { operation_id: key, action: PermitAction::Resume, runtime_id: other, generation: 8, controller_uid: uid, resource_version: version });
        let generation = same_launch(&stored, &ProviderPermit { operation_id: key, action: PermitAction::Resume, runtime_id: runtime, generation: 9, controller_uid: uid, resource_version: version });
        let controller = same_launch(&stored, &ProviderPermit { operation_id: key, action: PermitAction::Resume, runtime_id: runtime, generation: 8, controller_uid: other, resource_version: version });
        let revision = same_launch(&stored, &ProviderPermit { operation_id: key, action: PermitAction::Resume, runtime_id: runtime, generation: 8, controller_uid: uid, resource_version: other });
        let same = same_launch(&stored, &again);
        assert(same && !operation && !action && !machine && !generation && !controller && !revision); // checks same_launch_rule with image_update_permits_client::a_launch_is_the_same_in_every_field in image_update_permits::a_return_repeats_only_its_recorded_end
    }

    pub fn a_return_repeats_only_its_recorded_end<L, S: Copy + FnOnce(&L, &L) -> bool>(operation_id: &str, launch: &L, again: &L, other: &L, same: S)
        requires
            same.requires((launch, again)), one_comparison(same, launch, again), same.ensures((launch, again), true),
            same.requires((launch, other)), one_comparison(same, launch, other), same.ensures((launch, other), false),
    {
        let unread = |a: &L, b: &L| -> (same: bool) requires false, { true };
        let closed = same_target_end(&end(operation_id, 8, Some(launch)), &end(operation_id, 8, Some(again)), same);
        let open = same_target_end(&end(operation_id, 6, None), &end(operation_id, 6, None), unread);
        let changed = same_target_end(&end(operation_id, 8, Some(launch)), &end(operation_id, 8, Some(other)), same);
        let hidden = same_target_end(&end(operation_id, 8, Some(launch)), &end(operation_id, 8, None), unread);
        let added = same_target_end(&end(operation_id, 8, None), &end(operation_id, 8, Some(launch)), unread);
        let moved = same_target_end(&end(operation_id, 6, None), &end(operation_id, 7, None), unread);
        assert(closed && open && !changed && !hidden && !added && !moved); // checks same_target_end_rule with image_update_permits_client::a_return_repeats_only_its_recorded_end in image_update_permits::a_return_repeats_only_its_recorded_end
    }

    pub fn a_return_takes_the_next_generation<E, F: FnOnce() -> Result<bool, E>>(finality: F, Ghost(ended): Ghost<Result<bool, E>>)
        requires finality.requires(()), one_late(finality), finality.ensures((), ended),
    {
        let unread = || -> (ended: Result<bool, E>) requires false, { Ok(true) };
        let next = rollback_leg_admitted(RollbackLeg { generation: 9, deadline_at_ms: 5 }, 8, finality);
        let same = rollback_leg_admitted(RollbackLeg { generation: 8, deadline_at_ms: 5 }, 8, unread);
        let endless = rollback_leg_admitted(RollbackLeg { generation: 9, deadline_at_ms: 0 }, 8, unread);
        let last = rollback_leg_admitted(RollbackLeg { generation: 0, deadline_at_ms: 5 }, u64::MAX, unread);
        assert(next == ended && same == Ok::<bool, E>(false) && endless == Ok::<bool, E>(false) && last == Ok::<bool, E>(false)); // checks rollback_leg_rule with image_update_permits_client::a_return_takes_the_next_generation in image_update_permits::a_return_follows_the_target
    }

    pub fn each_effect_carries_its_generation<E, F: Copy + FnOnce() -> Result<u64, E>>(source: F, Ghost(found): Ghost<Result<u64, E>>)
        requires source.requires(()), one_late(source), source.ensures((), found),
    {
        let unread = || -> (source: Result<u64, E>) requires false, { Ok(0) };
        let leg = Some(RollbackGenerations { suspended: 7, leg: 9 });
        let start = permit_generation(ImageUpdateEffect::StartTarget, 8, leg, source);
        let original = permit_generation(ImageUpdateEffect::SuspendOriginal, 8, None, source);
        let target = permit_generation(ImageUpdateEffect::SuspendTarget, 8, leg, unread);
        let anchor = permit_generation(ImageUpdateEffect::StartAnchor, 8, leg, unread);
        let end = permit_generation(ImageUpdateEffect::SuspendAnchor, 8, leg, unread);
        let unreserved = permit_generation(ImageUpdateEffect::StartAnchor, 8, None, unread);
        let ghost of_source = match found { Ok(generation) => Ok::<Option<u64>, E>(Some(generation)), Err(error) => Err(error) };
        assert(start == of_source && original == of_source && target == Ok::<Option<u64>, E>(Some(8)) && anchor == Ok::<Option<u64>, E>(Some(7)) && end == Ok::<Option<u64>, E>(Some(9)) && unreserved == Ok::<Option<u64>, E>(None)); // checks permit_generation_rule with image_update_permits_client::each_effect_carries_its_generation in image_update_permits::each_effect_carries_its_generation
    }

    pub fn a_resume_names_the_version_it_replaces<E, H: Copy + FnOnce() -> Result<String, E>, B: FnOnce() -> Result<String, E>>(
        home: &str, image: &str, original: &str, attached: H, broken: B, Ghost(name): Ghost<String>, Ghost(error): Ghost<E>,
    )
        requires
            image@ != original@, name@ == home@,
            attached.requires(()), one_text(attached), attached.ensures((), Ok(name)),
            broken.requires(()), one_text(broken), broken.ensures((), Err(error)),
    {
        let unread = || -> (home: Result<String, E>) requires false, { Ok(String::new()) };
        let row = target("update", image, original, "runtime");
        let expected = ExpectedPredecessor { uid: "uid", resource_version: "7", generation: 6 };
        let source = PolicyPredecessor { uid: "uid", resource_version: "7", generation: 6, home_identity: home, image: original };
        let wrong = PolicyPredecessor { uid: "uid", resource_version: "7", generation: 6, home_identity: home, image };
        let exact = permit_predecessor_matches(PermitAction::Resume, Some(&source), &expected, &row, attached);
        let other = permit_predecessor_matches(PermitAction::Resume, Some(&wrong), &expected, &row, attached);
        let failed = permit_predecessor_matches(PermitAction::Resume, Some(&source), &expected, &row, broken);
        let missing = permit_predecessor_matches(PermitAction::Resume, None, &expected, &row, unread);
        let suspend = permit_predecessor_matches(PermitAction::Suspend, None, &expected, &row, unread);
        let needless = permit_predecessor_matches(PermitAction::Suspend, Some(&source), &expected, &row, unread);
        assert(exact == Ok::<bool, E>(true) && other == Ok::<bool, E>(false) && failed == Err::<bool, E>(error) && missing == Ok::<bool, E>(false) && suspend == Ok::<bool, E>(true) && needless == Ok::<bool, E>(false)); // checks permit_predecessor_rule with image_update_permits_client::a_resume_names_the_version_it_replaces in image_update_permits::a_resume_names_the_version_it_replaces
    }

    pub fn only_the_stored_permit_is_refreshed<P, S: Copy + FnOnce(&P, &P) -> bool>(stored: &P, again: &P, changed: &P, same: S)
        requires
            same.requires((again, stored)), one_comparison(same, again, stored), same.ensures((again, stored), true),
            same.requires((changed, stored)), one_comparison(same, changed, stored), same.ensures((changed, stored), false),
            same.requires((stored, again)), one_comparison(same, stored, again), same.ensures((stored, again), true),
            same.requires((stored, changed)), one_comparison(same, stored, changed), same.ensures((stored, changed), false),
    {
        let unread = |a: &P, b: &P| -> (same: bool) requires false, { true };
        let read = permit_step(Some(stored), None, None, unread);
        let own = permit_step(Some(stored), None, Some(again), same);
        let other = permit_step(Some(stored), None, Some(changed), same);
        let first = permit_step(None, None, Some(again), unread);
        let absent = permit_step(None, None, None, unread);
        let refresh = permit_step(Some(stored), Some(again), Some(changed), same);
        let stale = permit_step(Some(stored), Some(changed), Some(again), same);
        let gone = permit_step(None, Some(again), Some(changed), unread);
        let unproposed = permit_step(Some(stored), Some(again), None, same);
        assert(read is Replay && own is Replay && other is Supersede && (first matches PermitStep::Reserve(new) && new == again) && absent is Absent && (refresh matches PermitStep::Refresh(new) && new == changed) && stale is Supersede && gone is Supersede && unproposed is Unproposed); // checks permit_step_rule with image_update_permits_client::only_the_stored_permit_is_refreshed in image_update_permits::a_stored_permit_keeps_its_place
    }

    pub fn a_refresh_ends_with_the_next_step() {
        let quiet = |boot| -> (quiet: Option<RecoveryQuiet<u8, u8>>) ensures quiet == Some(RecoveryQuiet::<u8, u8> { boot, quiescence: Some(1) })
            { Some(RecoveryQuiet { boot, quiescence: Some(1) }) };
        let target = refresh_later_fields(ImageUpdateEffect::SuspendTarget, Some(1u8), None::<RecoveryQuiet<u8, u8>>);
        let original = refresh_later_fields(ImageUpdateEffect::SuspendOriginal, None::<u8>, quiet(None));
        let booted = refresh_later_fields(ImageUpdateEffect::SuspendOriginal, None::<u8>, quiet(Some(1)));
        let running = refresh_later_fields(ImageUpdateEffect::SuspendRollbackSource, Some(1u8), quiet(None));
        let start = refresh_later_fields(ImageUpdateEffect::StartTarget, None::<u8>, quiet(None));
        assert(target is Some && target->0@[0]@ == "op_image_update_rollback"@ && original is Some && original->0@[0]@ == "op_image_update_start_target"@ && booted is None && running is None && start is None); // checks refresh_later_fields_rule with image_update_permits_client::a_refresh_ends_with_the_next_step in image_update_permits::only_an_open_suspend_is_refreshed
    }

    pub fn one_stored_field_begins_the_later_step(stored: u8) {
        let first = later_step_begun([Some(stored), None]);
        let second = later_step_begun([None, Some(stored)]);
        let open = later_step_begun([None::<u8>, None]);
        assert(first && second && !open); // checks later_step_begun_rule with image_update_permits_client::one_stored_field_begins_the_later_step in image_update_permits::one_stored_field_begins_the_later_step
    }

    pub fn an_unconfirmed_permit_is_not_used() {
        let committed = permit_usable(PhaseResult::Committed);
        let unknown = permit_usable(PhaseResult::CommitUnknown);
        let aborted = permit_usable(PhaseResult::CommitAborted);
        let failed = permit_usable(PhaseResult::CommitFailed);
        assert(committed && !unknown && !aborted && !failed); // checks permit_usable_rule with image_update_permits_client::an_unconfirmed_permit_is_not_used in image_update_permits::an_unconfirmed_permit_is_not_used
    }

    pub fn a_later_step_ends_the_refresh<E, A: FnOnce() -> bool, N: FnOnce() -> bool, V: FnOnce() -> Result<(), E>, U: FnOnce() -> bool>(
        begun: A, open: N, validate: V, unchanged: U, Ghost(valid): Ghost<Result<(), E>>, Ghost(same): Ghost<bool>,
    )
        requires
            begun.requires(()), one_late(begun), begun.ensures((), true), open.requires(()), one_late(open), open.ensures((), false),
            validate.requires(()), one_late(validate), validate.ensures((), valid), unchanged.requires(()), one_late(unchanged), unchanged.ensures((), same),
    {
        let unjudged = || -> (valid: Result<(), E>) requires false, { Ok(()) };
        let unread = || -> (same: bool) requires false, { true };
        let later = refresh_step(begun, unjudged, unread);
        let own = refresh_step(open, validate, unchanged);
        assert(later == Ok::<RefreshStep, E>(RefreshStep::Supersede) && own == match valid { Err(error) => Err(error), Ok(_) => Ok::<RefreshStep, E>(if same { RefreshStep::Replay } else { RefreshStep::Replace }) }); // checks refresh_step_rule with image_update_permits_client::a_later_step_ends_the_refresh in image_update_permits::a_later_step_ends_the_refresh
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::image_update_permit_rules::*;

    /// The same inputs have one answer.
    proof fn target_admitted_has_one_answer<Call3: FnOnce(&str) -> bool>(
        target: &AdmittedTarget<'_>, operation: &UpdateOperation<'_>, rollback_image: Option<&str>, immutable: Call3, one: bool, other: bool,
    )
        requires
            immutable.requires((target.target_image,)), one_result_of(immutable, target.target_image),
            target_admitted_rule(target, operation, rollback_image, immutable, one),
            target_admitted_rule(target, operation, rollback_image, immutable, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn source_generation_has_one_answer<Call3: FnOnce() -> bool, Call4: FnOnce() -> bool>(
        recovery: Option<OpenRecovery<'_>>, operation_id: &str, original: Option<u64>, valid: Call3, keeps_original: Call4, one: Option<u64>, other: Option<u64>,
    )
        requires
            recovery is Some ==> valid.requires(()) && one_late(valid) && keeps_original.requires(()) && one_late(keeps_original),
            source_generation_rule(recovery, operation_id, original, valid, keeps_original, one),
            source_generation_rule(recovery, operation_id, original, valid, keeps_original, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn target_finality_admitted_has_one_answer<L, E, Call3: FnOnce() -> Result<Option<L>, E>, Call4: FnOnce(&L, &L) -> bool>(
        finality: &TargetFinality<'_, L>, target: &AdmittedTarget<'_>, source_generation: u64, recorded: Call3, same: Call4, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            target_finality_named(finality, target, source_generation) ==> recorded.requires(()) && one_late(recorded),
            finality.closed_launch is Some ==> (forall|stored: &L| #[trigger] same.requires((stored, finality.closed_launch->0)))
                && (forall|stored: &L| #[trigger] one_comparison(same, stored, finality.closed_launch->0)),
            target_finality_rule(finality, target, source_generation, recorded, same, one),
            target_finality_rule(finality, target, source_generation, recorded, same, other),
        ensures
            one == other,
    {
        if target_finality_named(finality, target, source_generation) {
            let row = choose|row: Result<Option<L>, E>| #[trigger] recorded.ensures((), row);
            match (row, finality.closed_launch) {
                (Ok(Some(launch)), Some(closed)) => assert(one_comparison(same, &launch, closed)),
                _ => {},
            }
        }
    }

    /// The same inputs have one answer.
    proof fn same_target_end_has_one_answer<L, Call2: FnOnce(&L, &L) -> bool>(
        stored: &TargetFinality<'_, L>, proposed: &TargetFinality<'_, L>, launch: Call2, one: bool, other: bool,
    )
        requires
            stored.closed_launch is Some && proposed.closed_launch is Some
            ==> launch.requires((stored.closed_launch->0, proposed.closed_launch->0)) && one_comparison(launch, stored.closed_launch->0, proposed.closed_launch->0),
            same_target_end_rule(stored, proposed, launch, one),
            same_target_end_rule(stored, proposed, launch, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn rollback_leg_admitted_has_one_answer<E, Call2: FnOnce() -> Result<bool, E>>(
        leg: RollbackLeg, target_generation: u64, finality: Call2, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            rollback_leg_answers(leg, target_generation, finality),
            rollback_leg_rule(leg, target_generation, finality, one),
            rollback_leg_rule(leg, target_generation, finality, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn permit_generation_has_one_answer<E, Call3: FnOnce() -> Result<u64, E>>(
        effect: ImageUpdateEffect, target_generation: u64, rollback: Option<RollbackGenerations>, source: Call3, one: Result<Option<u64>, E>, other: Result<Option<u64>, E>,
    )
        requires
            !(effect is SuspendTarget || effect is StartAnchor || effect is SuspendAnchor) ==> source.requires(()) && one_late(source),
            permit_generation_rule(effect, target_generation, rollback, source, one),
            permit_generation_rule(effect, target_generation, rollback, source, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn permit_predecessor_matches_has_one_answer<E, Call4: FnOnce() -> Result<String, E>>(
        action: PermitAction, predecessor: Option<&PolicyPredecessor<'_>>, expected: &ExpectedPredecessor<'_>, target: &AdmittedTarget<'_>, home: Call4, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            predecessor is Some && action is Resume ==> home.requires(()) && one_text(home),
            permit_predecessor_rule(action, predecessor, expected, target, home, one),
            permit_predecessor_rule(action, predecessor, expected, target, home, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn permit_step_has_one_answer<'a, P, Call3: FnOnce(&P, &P) -> bool>(
        stored: Option<&P>, refreshing: Option<&P>, proposed: Option<&'a P>, same: Call3, one: PermitStep<'a, P>, other: PermitStep<'a, P>,
    )
        requires
            stored is Some && refreshing is None && proposed is Some ==> same.requires((proposed->0, stored->0)) && one_comparison(same, proposed->0, stored->0),
            stored is Some && refreshing is Some ==> same.requires((stored->0, refreshing->0)) && one_comparison(same, stored->0, refreshing->0),
            permit_step_rule(stored, refreshing, proposed, same, one),
            permit_step_rule(stored, refreshing, proposed, same, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn refresh_step_has_one_answer<E, Call0: FnOnce() -> bool, Call1: FnOnce() -> Result<(), E>, Call2: FnOnce() -> bool>(
        later_step: Call0, validate: Call1, unchanged: Call2, one: Result<RefreshStep, E>, other: Result<RefreshStep, E>,
    )
        requires
            refresh_step_answers(later_step, validate, unchanged),
            refresh_step_rule(later_step, validate, unchanged, one),
            refresh_step_rule(later_step, validate, unchanged, other),
        ensures
            one == other,
    {
    }
}

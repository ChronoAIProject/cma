use cma_core_store::retained_provider_readback::rules::{PermitAction, ProviderPermit};
use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
use cma_core_store::sandbox_transactions::image_update_permit_rules::{
    permit_generation, permit_predecessor_matches, permit_step, permit_usable, refresh_later_fields, refresh_step,
    rollback_leg_admitted, same_launch, same_target_end, source_generation, target_admitted, target_finality_admitted, AdmittedTarget,
    ExpectedPredecessor, OpenRecovery, PermitStep, PolicyPredecessor, RecoveryQuiet, RefreshStep,
    RollbackGenerations, RollbackLeg, TargetFinality, UpdateOperation,
};
use cma_core_store::sandbox_transactions::phase_write_rules::PhaseResult;
use cma_core_store::sandbox_transactions::image_update_permit_rules::{permit_generation_rule, permit_predecessor_rule, permit_step_rule, refresh_step_rule, rollback_leg_rule, same_target_end_rule, source_generation_rule, target_admitted_rule, target_finality_rule};
use vstd::prelude::*;

verus! {
    fn target<'a>(operation_id: &'a str, image: &'a str, original: &'a str, runtime: &'a str) -> (target: AdmittedTarget<'a>)
        ensures target.operation_id@ == operation_id@, target.origin_fence == 4, target.generation == 8,
            target.target_image@ == image@, target.original_image@ == original@, target.original_runtime@ == runtime@,
    {
        AdmittedTarget { operation_id, origin_fence: 4, generation: 8, target_image: image, original_image: original, original_runtime: runtime }
    }

    pub fn only_the_operation_of_the_target_uses_it(operation_id: &str, image: &str, original: &str, other: &str)
        requires original@ != other@,
    {
        let row = target(operation_id, image, original, "runtime");
        let valid = |image: &str| -> (valid: bool) ensures valid { true };
        let invalid = |image: &str| -> (valid: bool) ensures !valid { false };
        let own = UpdateOperation { operation_id, origin_fence: 4, generation: 8 };
        let held = target_admitted(&row, &own, Some(original), valid);
        let replaced = target_admitted(&row, &own, Some(other), valid);
        let unrecorded = target_admitted(&row, &own, None, valid);
        let mutable = target_admitted(&row, &own, Some(original), invalid);
        let next = target_admitted(&row, &UpdateOperation { operation_id, origin_fence: 4, generation: 9 }, Some(original), valid);
        let later = target_admitted(&row, &UpdateOperation { operation_id, origin_fence: 5, generation: 8 }, Some(original), valid);
        assert(held && !replaced && !unrecorded && !mutable && !next && !later); // checks target_admitted_rule with image_update_permits_client::only_the_operation_of_the_target_uses_it in image_update_permits::a_target_belongs_to_its_operation
    }

    pub fn a_valid_recovery_names_the_source(operation_id: &str, other: &str, original: Option<u64>)
        requires operation_id@ != other@,
    {
        let yes = || -> (yes: bool) ensures yes { true };
        let no = || -> (yes: bool) ensures !yes { false };
        let open = |id| -> (open: OpenRecovery) ensures open == (OpenRecovery { operation_id: id, source_generation: 6 }) { OpenRecovery { operation_id: id, source_generation: 6 } };
        let settled = source_generation(None, operation_id, original, no, no);
        let recovered = source_generation(Some(open(operation_id)), operation_id, original, yes, yes);
        let foreign = source_generation(Some(open(other)), operation_id, original, yes, yes);
        let invalid = source_generation(Some(open(operation_id)), operation_id, original, no, yes);
        let moved = source_generation(Some(open(operation_id)), operation_id, original, yes, no);
        assert(settled == original && recovered == Some(6u64) && foreign is None && invalid is None && moved is None); // checks source_generation_rule with image_update_permits_client::a_valid_recovery_names_the_source in image_update_permits::a_recovery_replaces_the_original_generation
    }

    pub fn the_target_ends_only_with_a_closed_launch(operation_id: &str, launch: u64) {
        let row = target(operation_id, "target", "original", "runtime");
        let end = |suspended: u64, closed| -> (end: TargetFinality<u64>)
            ensures end.operation_id@ == operation_id@, end.origin_fence == 4, end.runtime_id@ == "runtime"@,
                end.target_generation == 8, end.suspended_generation == suspended, end.closed_launch == closed,
        { TargetFinality { operation_id, origin_fence: 4, runtime_id: "runtime", target_generation: 8, suspended_generation: suspended, closed_launch: closed } };
        let stored = || -> (row: Result<Option<u64>, u8>) ensures row == Ok::<Option<u64>, u8>(Some(launch)) { Ok(Some(launch)) };
        let missing = || -> (row: Result<Option<u64>, u8>) ensures row == Ok::<Option<u64>, u8>(None) { Ok(None) };
        let same = |a: &u64, b: &u64| -> (same: bool) ensures same == (*a == *b) { *a == *b };
        let closed = target_finality_admitted(&end(8, Some(&launch)), &row, 6, stored, same);
        let open = target_finality_admitted(&end(8, None), &row, 6, missing, same);
        let untouched = target_finality_admitted(&end(6, None), &row, 6, missing, same);
        let hidden = target_finality_admitted(&end(6, None), &row, 6, stored, same);
        let foreign = target_finality_admitted(&end(7, Some(&launch)), &row, 6, stored, same);
        assert(closed == Ok::<bool, u8>(true) && open == Ok::<bool, u8>(false) && untouched == Ok::<bool, u8>(true) && hidden == Ok::<bool, u8>(false) && foreign == Ok::<bool, u8>(false)); // checks target_finality_rule with image_update_permits_client::the_target_ends_only_with_a_closed_launch in image_update_permits::a_target_ends_with_its_closed_launch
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

    pub fn a_return_repeats_only_its_recorded_end(operation_id: &str, launch: u64, other: u64)
        requires launch != other,
    {
        let end = |suspended: u64, closed| -> (end: TargetFinality<u64>)
            ensures end.operation_id@ == operation_id@, end.origin_fence == 4, end.runtime_id@ == "runtime"@,
                end.target_generation == 8, end.suspended_generation == suspended, end.closed_launch == closed,
        { TargetFinality { operation_id, origin_fence: 4, runtime_id: "runtime", target_generation: 8, suspended_generation: suspended, closed_launch: closed } };
        let same = |a: &u64, b: &u64| -> (same: bool) ensures same == (*a == *b) { *a == *b };
        let closed = same_target_end(&end(8, Some(&launch)), &end(8, Some(&launch)), same);
        let open = same_target_end(&end(6, None), &end(6, None), same);
        let changed = same_target_end(&end(8, Some(&launch)), &end(8, Some(&other)), same);
        let hidden = same_target_end(&end(8, Some(&launch)), &end(8, None), same);
        let added = same_target_end(&end(8, None), &end(8, Some(&launch)), same);
        let moved = same_target_end(&end(6, None), &end(7, None), same);
        assert(closed && open && !changed && !hidden && !added && !moved); // checks same_target_end_rule with image_update_permits_client::a_return_repeats_only_its_recorded_end in image_update_permits::a_return_repeats_only_its_recorded_end
    }

    pub fn a_return_takes_the_next_generation() {
        let ended = || -> (ended: Result<bool, u8>) ensures ended == Ok::<bool, u8>(true) { Ok(true) };
        let next = rollback_leg_admitted(RollbackLeg { generation: 9, deadline_at_ms: 5 }, 8, ended);
        let same = rollback_leg_admitted(RollbackLeg { generation: 8, deadline_at_ms: 5 }, 8, ended);
        let endless = rollback_leg_admitted(RollbackLeg { generation: 9, deadline_at_ms: 0 }, 8, ended);
        let last = rollback_leg_admitted(RollbackLeg { generation: 0, deadline_at_ms: 5 }, u64::MAX, ended);
        assert(next == Ok::<bool, u8>(true) && same == Ok::<bool, u8>(false) && endless == Ok::<bool, u8>(false) && last == Ok::<bool, u8>(false)); // checks rollback_leg_rule with image_update_permits_client::a_return_takes_the_next_generation in image_update_permits::a_return_follows_the_target
    }

    pub fn each_effect_carries_its_generation() {
        let source = || -> (source: Result<u64, u8>) ensures source == Ok::<u64, u8>(6) { Ok(6) };
        let leg = Some(RollbackGenerations { suspended: 7, leg: 9 });
        let start = permit_generation(ImageUpdateEffect::StartTarget, 8, leg, source);
        let target = permit_generation(ImageUpdateEffect::SuspendTarget, 8, leg, source);
        let anchor = permit_generation(ImageUpdateEffect::StartAnchor, 8, leg, source);
        let end = permit_generation(ImageUpdateEffect::SuspendAnchor, 8, leg, source);
        let unreserved = permit_generation(ImageUpdateEffect::StartAnchor, 8, None, source);
        assert(start == Ok::<Option<u64>, u8>(Some(6)) && target == Ok::<Option<u64>, u8>(Some(8)) && anchor == Ok::<Option<u64>, u8>(Some(7)) && end == Ok::<Option<u64>, u8>(Some(9)) && unreserved == Ok::<Option<u64>, u8>(None)); // checks permit_generation_rule with image_update_permits_client::each_effect_carries_its_generation in image_update_permits::each_effect_carries_its_generation
    }

    pub fn a_resume_names_the_version_it_replaces(home: String, image: &str, original: &str)
        requires image@ != original@,
    {
        let row = target("update", image, original, "runtime");
        let ghost name = home@;
        let attached = || -> (home: Result<String, u8>) ensures home is Ok && home->Ok_0@ == name { Ok(home.clone()) };
        let expected = ExpectedPredecessor { uid: "uid", resource_version: "7", generation: 6 };
        let source = PolicyPredecessor { uid: "uid", resource_version: "7", generation: 6, home_identity: home.as_str(), image: original };
        let wrong = PolicyPredecessor { uid: "uid", resource_version: "7", generation: 6, home_identity: home.as_str(), image };
        let exact = permit_predecessor_matches(PermitAction::Resume, Some(&source), &expected, &row, attached);
        let other = permit_predecessor_matches(PermitAction::Resume, Some(&wrong), &expected, &row, attached);
        let missing = permit_predecessor_matches(PermitAction::Resume, None, &expected, &row, attached);
        let suspend = permit_predecessor_matches(PermitAction::Suspend, None, &expected, &row, attached);
        let needless = permit_predecessor_matches(PermitAction::Suspend, Some(&source), &expected, &row, attached);
        assert(exact == Ok::<bool, u8>(true) && other == Ok::<bool, u8>(false) && missing == Ok::<bool, u8>(false) && suspend == Ok::<bool, u8>(true) && needless == Ok::<bool, u8>(false)); // checks permit_predecessor_rule with image_update_permits_client::a_resume_names_the_version_it_replaces in image_update_permits::a_resume_names_the_version_it_replaces
    }

    pub fn only_the_stored_permit_is_refreshed() {
        let same = |a: &u64, b: &u64| -> (same: bool) ensures same == (*a == *b) { *a == *b };
        let read = permit_step(Some(&1), None, None, same);
        let own = permit_step(Some(&1), None, Some(&1), same);
        let other = permit_step(Some(&1), None, Some(&2), same);
        let first = permit_step(None, None, Some(&1), same);
        let absent = permit_step(None, None, None, same);
        let refresh = permit_step(Some(&1), Some(&1), Some(&2), same);
        let stale = permit_step(Some(&1), Some(&3), Some(&2), same);
        let gone = permit_step(None, Some(&1), Some(&2), same);
        let unproposed = permit_step(Some(&1), Some(&1), None, same);
        assert(read is Replay && own is Replay && other is Supersede && (first matches PermitStep::Reserve(new) && *new == 1) && absent is Absent && (refresh matches PermitStep::Refresh(new) && *new == 2) && stale is Supersede && gone is Supersede && unproposed is Unproposed); // checks permit_step_rule with image_update_permits_client::only_the_stored_permit_is_refreshed in image_update_permits::a_stored_permit_keeps_its_place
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

    pub fn an_unconfirmed_permit_is_not_used() {
        let committed = permit_usable(PhaseResult::Committed);
        let unknown = permit_usable(PhaseResult::CommitUnknown);
        let aborted = permit_usable(PhaseResult::CommitAborted);
        let failed = permit_usable(PhaseResult::CommitFailed);
        assert(committed && !unknown && !aborted && !failed); // checks permit_usable_rule with image_update_permits_client::an_unconfirmed_permit_is_not_used in image_update_permits::an_unconfirmed_permit_is_not_used
    }

    pub fn a_later_step_ends_the_refresh() {
        let yes = || -> (yes: bool) ensures yes { true };
        let no = || -> (yes: bool) ensures !yes { false };
        let valid = || -> (valid: Result<(), u8>) ensures valid == Ok::<(), u8>(()) { Ok(()) };
        let invalid = || -> (valid: Result<(), u8>) ensures valid == Err::<(), u8>(4) { Err(4) };
        let later = refresh_step(yes, invalid, yes);
        let refused = refresh_step(no, invalid, yes);
        let unchanged = refresh_step(no, valid, yes);
        let changed = refresh_step(no, valid, no);
        assert(later == Ok::<RefreshStep, u8>(RefreshStep::Supersede) && refused == Err::<RefreshStep, u8>(4) && unchanged == Ok::<RefreshStep, u8>(RefreshStep::Replay) && changed == Ok::<RefreshStep, u8>(RefreshStep::Replace)); // checks refresh_step_rule with image_update_permits_client::a_later_step_ends_the_refresh in image_update_permits::a_later_step_ends_the_refresh
    }

    proof fn target_admitted_has_one_answer<F: FnOnce(&str) -> bool>(
        target: &AdmittedTarget<'_>, operation: &UpdateOperation<'_>, rollback_image: Option<&str>, immutable: F,
        one: bool, other: bool,
    )
        requires
            cma_core_store::rules::answers_one_result_to(immutable, target.target_image),
            target_admitted_rule(target, operation, rollback_image, immutable, one),
            target_admitted_rule(target, operation, rollback_image, immutable, other),
        ensures
            one == other,
    {
    }

    proof fn source_generation_has_one_answer<V: FnOnce() -> bool, K: FnOnce() -> bool>(
        recovery: Option<OpenRecovery<'_>>, operation_id: &str, original: Option<u64>, valid: V, keeps_original: K,
        one: Option<u64>, other: Option<u64>,
    )
        requires
            cma_core_store::rules::answers_one_result(valid),
            cma_core_store::rules::answers_one_result(keeps_original),
            source_generation_rule(recovery, operation_id, original, valid, keeps_original, one),
            source_generation_rule(recovery, operation_id, original, valid, keeps_original, other),
        ensures
            one == other,
    {
    }

    proof fn target_finality_admitted_has_one_answer<L, E, R: FnOnce() -> Result<Option<L>, E>, F: FnOnce(&L, &L) -> bool>(
        finality: &TargetFinality<'_, L>, target: &AdmittedTarget<'_>, source_generation: u64, recorded: R, same: F,
        one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            cma_core_store::rules::answers_one_result(recorded),
            forall|launch: L| #[trigger] recorded.ensures((), Ok::<Option<L>, E>(Some(launch))) && finality.closed_launch is Some ==> cma_core_store::rules::answers_one_result_for(same, &launch, finality.closed_launch->0),
            target_finality_rule(finality, target, source_generation, recorded, same, one),
            target_finality_rule(finality, target, source_generation, recorded, same, other),
        ensures
            one == other,
    {
    }

    proof fn same_target_end_has_one_answer<L, F: FnOnce(&L, &L) -> bool>(
        stored: &TargetFinality<'_, L>, proposed: &TargetFinality<'_, L>, launch: F,
        one: bool, other: bool,
    )
        requires
            stored.closed_launch is Some && proposed.closed_launch is Some ==> cma_core_store::rules::answers_one_result_for(launch, stored.closed_launch->0, proposed.closed_launch->0),
            same_target_end_rule(stored, proposed, launch, one),
            same_target_end_rule(stored, proposed, launch, other),
        ensures
            one == other,
    {
    }

    proof fn rollback_leg_admitted_has_one_answer<E, F: FnOnce() -> Result<bool, E>>(
        leg: RollbackLeg, target_generation: u64, finality: F,
        one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            cma_core_store::rules::answers_one_result(finality),
            rollback_leg_rule(leg, target_generation, finality, one),
            rollback_leg_rule(leg, target_generation, finality, other),
        ensures
            one == other,
    {
    }

    proof fn permit_generation_has_one_answer<E, F: FnOnce() -> Result<u64, E>>(
        effect: ImageUpdateEffect, target_generation: u64, rollback: Option<RollbackGenerations>, source: F,
        one: Result<Option<u64>, E>, other: Result<Option<u64>, E>,
    )
        requires
            cma_core_store::rules::answers_one_result(source),
            permit_generation_rule(effect, target_generation, rollback, source, one),
            permit_generation_rule(effect, target_generation, rollback, source, other),
        ensures
            one == other,
    {
    }

    proof fn permit_predecessor_matches_has_one_answer<E, F: FnOnce() -> Result<String, E>>(
        action: PermitAction, predecessor: Option<&PolicyPredecessor<'_>>, expected: &ExpectedPredecessor<'_>, target: &AdmittedTarget<'_>, home: F,
        one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            cma_core_store::rules::answers_one_result_text(home),
            permit_predecessor_rule(action, predecessor, expected, target, home, one),
            permit_predecessor_rule(action, predecessor, expected, target, home, other),
        ensures
            one == other,
    {
    }

    proof fn permit_step_has_one_answer<P, F: FnOnce(&P, &P) -> bool>(
        stored: Option<&P>, refreshing: Option<&P>, proposed: Option<&P>, same: F,
        one: PermitStep<P>, other: PermitStep<P>,
    )
        requires
            stored is Some && refreshing is None && proposed is Some ==> cma_core_store::rules::answers_one_result_for(same, proposed->0, stored->0),
            stored is Some && refreshing is Some ==> cma_core_store::rules::answers_one_result_for(same, stored->0, refreshing->0),
            permit_step_rule(stored, refreshing, proposed, same, one),
            permit_step_rule(stored, refreshing, proposed, same, other),
        ensures
            one == other,
    {
    }

    proof fn refresh_step_has_one_answer<E, L: FnOnce() -> bool, V: FnOnce() -> Result<(), E>, U: FnOnce() -> bool>(
        later_step: L, validate: V, unchanged: U,
        one: Result<RefreshStep, E>, other: Result<RefreshStep, E>,
    )
        requires
            cma_core_store::rules::answers_one_result(later_step),
            cma_core_store::rules::answers_one_result(validate),
            cma_core_store::rules::answers_one_result(unchanged),
            refresh_step_rule(later_step, validate, unchanged, one),
            refresh_step_rule(later_step, validate, unchanged, other),
        ensures
            one == other,
    {
    }
}

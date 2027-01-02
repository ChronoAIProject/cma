use cma_operation_runner::fenced_timeout::{
    pause_rules::{pause_action, effect_with_current_custody, pause_cancellation_runtime_ready, pause_fences, pause_generation, pause_publication_needs_current_custody, rollback_receiver_scope},
    OperationResource, PhaseBError,
};
use cma_operation_runner::fenced_timeout::pause_rules::{
    pause_cancellation_after_fence, pause_cancellation_binding, pause_restore_plan,
    pause_restore_step, pause_snapshot_read,
    pause_suspend_admitted, pause_suspend_eligibility, pause_suspend_source, ParkedAgent, ParkedAgentRecord,
    PauseCancellationInspection, PauseRestoreStep, PauseSuspendError, PauseSuspendSourceError,
};
use cma_operation_runner::fenced_timeout::{
    pause_rules::{pause_cancellation_permit, pause_cancellation_snapshot_matches, pause_publication_receipt, PauseCancellationPermit, PauseCancellationRuntime, PauseCancellationSnapshot},
    Confirmed, QuiescenceTarget,
};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    runtime_binding::{exact_runtime_binding_fields, RuntimeBinding},
    status::{AgentStatus, SandboxStatus},
};
use vstd::prelude::*;

verus! {

pub fn check_pause_cancellation_after_fence(observed: Result<bool, u64>) {
    let selected = pause_cancellation_after_fence(observed);
    let closure = pause_cancellation_after_fence::<u64>(Ok(true));
    let refusal = pause_cancellation_after_fence::<u64>(Ok(false));
    let failure = pause_cancellation_after_fence(Err(47u64));
    let ghost exact = ((selected == Ok(PauseCancellationInspection::Inspect)) == (observed == Ok(true)))
        && ((selected == Ok(PauseCancellationInspection::Wait)) == (observed == Ok(false)))
        && (forall|error: u64| selected == Err(error) <==> observed == Err(error))
        && (closure == Ok(PauseCancellationInspection::Inspect))
        && (refusal == Ok(PauseCancellationInspection::Wait))
        && failure == Err(47);
    assert(exact); // checks pause_cancellation_after_fence_result with pause_client::check_pause_cancellation_after_fence in fenced_timeout::retained_pause::pause_cancellation_inspects_only_after_confirmed_dispatch_closure
}

pub fn check_pause_cancellation_permit() {
    let applied = pause_cancellation_permit(Confirmed::Applied(Some(13u64)));
    let replayed = pause_cancellation_permit(Confirmed::Replayed(Some(27u64)));
    let applied_absent = pause_cancellation_permit(Confirmed::<Option<u64>>::Applied(None));
    let replayed_absent = pause_cancellation_permit(Confirmed::<Option<u64>>::Replayed(None));
    let stale = pause_cancellation_permit(Confirmed::<Option<u64>>::StaleFence);
    let superseded = pause_cancellation_permit(Confirmed::<Option<u64>>::Superseded);
    let ghost exact = (applied matches PauseCancellationPermit::Fence(permit) && permit == 13)
        && (replayed matches PauseCancellationPermit::Fence(permit) && permit == 27)
        && applied_absent is NoDispatch && replayed_absent is NoDispatch
        && stale is Refuse && superseded is Refuse;
    assert(exact); // checks pause_cancellation_permit_result with pause_client::check_pause_cancellation_permit in fenced_timeout::retained_pause::pause_cancellation_uses_only_confirmed_dispatch
}

pub fn check_pause_restore_step() {
    proof { reveal_strlit("agent"); reveal_strlit("parent"); reveal_strlit("owner"); }
    let row = 47u64;
    let mut saved = ParkedAgentRecord { id: "agent", fence: 8, observed: Some(ParkedAgent {
        id: "agent", parent: "parent", owner: "owner", fence: 8, status: AgentStatus::Paused,
        generation: Some(3), has_turn: false, has_timeout: false, row: &row,
    }) };
    let restored = pause_restore_step("parent", "owner", 3, &saved);
    let wrong_generation = pause_restore_step("parent", "owner", 4, &saved);
    saved.fence = 7;
    let displaced = pause_restore_step("parent", "owner", 4, &saved);
    let ghost exact = (restored matches PauseRestoreStep::Restore(value) && *value == 47)
        && wrong_generation is Refuse && displaced is Skip;
    assert(exact); // checks pause_restore_step_result with pause_client::check_pause_restore_step in fenced_timeout::retained_pause::rollback_restores_only_the_exact_still_parked_agent
}

pub fn check_pause_restore_plan() {
    proof { reveal_strlit("agent"); reveal_strlit("parent"); reveal_strlit("owner"); }
    let row = 47u64;
    let records = [
        ParkedAgentRecord { id: "agent", fence: 8, observed: Some(ParkedAgent {
            id: "agent", parent: "parent", owner: "owner", fence: 8, status: AgentStatus::Paused,
            generation: Some(3), has_turn: false, has_timeout: false, row: &row,
        }) },
        ParkedAgentRecord { id: "absent", fence: 11, observed: None },
        ParkedAgentRecord { id: "agent", fence: 8, observed: Some(ParkedAgent {
            id: "agent", parent: "parent", owner: "owner", fence: 8, status: AgentStatus::Paused,
            generation: Some(3), has_turn: true, has_timeout: false, row: &row,
        }) },
    ];
    let steps = pause_restore_plan("parent", "owner", 3, &records);
    let empty = pause_restore_plan::<u64>("parent", "owner", 3, &[]);
    let ghost exact = steps@.len() == 3 && empty@.len() == 0
        && (steps@[0] matches PauseRestoreStep::Restore(value) && *value == 47)
        && steps@[1] is Skip && steps@[2] is Refuse;
    assert(exact); // checks pause_restore_plan_result with pause_client::check_pause_restore_plan in fenced_timeout::retained_pause::rollback_plan_preserves_all_recorded_positions
}

pub fn check_pause_action(claimed: &str, observed: &str) {
    let action = pause_action(
        &OperationResource::Sandbox, claimed, observed, MajorOpKind::PauseSandbox,
        OpExecPhase::Executing, SandboxStatus::Pausing,
    );
    assert(action is Suspend <==> claimed@ == observed@); // checks pause_action_result with pause_client::check_pause_action in fenced_timeout::retained_pause::pause_requires_the_actual_claim
    let rollback = pause_action(
        &OperationResource::Sandbox, claimed, claimed, MajorOpKind::PauseSandbox,
        OpExecPhase::FencingRollback, SandboxStatus::Pausing,
    );
    assert(rollback is ConfirmCancellation);
    let active = pause_action(
        &OperationResource::Sandbox, claimed, claimed, MajorOpKind::PauseSandbox,
        OpExecPhase::Executing, SandboxStatus::Active,
    );
    assert(active is Refuse);
    let refused = pause_action(
        &OperationResource::Sandbox, claimed, claimed, MajorOpKind::ReviveSandbox,
        OpExecPhase::Executing, SandboxStatus::Pausing,
    );
    assert(refused is Refuse);
}

pub fn check_pause_suspend_admitted(resource: &OperationResource, claimed: &str, observed: &str, kind: MajorOpKind, phase: OpExecPhase, status: SandboxStatus) {
    let selected = pause_suspend_admitted(resource, claimed, observed, kind, phase, status);
    let admitted = pause_suspend_admitted(&OperationResource::Sandbox, "sandbox", "sandbox", MajorOpKind::PauseSandbox, OpExecPhase::Executing, SandboxStatus::Pausing);
    let rollback = pause_suspend_admitted(&OperationResource::Sandbox, "sandbox", "sandbox", MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback, SandboxStatus::Pausing);
    let changed = pause_suspend_admitted(&OperationResource::Sandbox, "sandbox", "other", MajorOpKind::PauseSandbox, OpExecPhase::Executing, SandboxStatus::Pausing);
    proof { reveal_strlit("sandbox"); reveal_strlit("other"); }
    assert(admitted && !rollback && !changed && (selected <==> resource is Sandbox && claimed@ == observed@ && kind is PauseSandbox && phase is Executing && status is Pausing)); // checks pause_suspend_admitted_result with pause_client::check_pause_suspend_admitted in fenced_timeout::retained_pause::pause_orders_permit_fences_suspend_and_verification
}

pub fn check_pause_fences(roster: &[AgentStatus]) {
    let selected = pause_fences(roster);
    let ghost registered = (forall|i: usize| (i as int) < roster@.len() ==> (#[trigger] selected@.contains(i) <==> roster@[i as int] is Paused))
        && (forall|position: int| 0 <= position < selected@.len() ==>
            #[trigger] selected@[position] < roster@.len() && roster@[selected@[position] as int] is Paused)
        && (forall|position: int| 0 < position < selected@.len() ==> selected@[position - 1] < #[trigger] selected@[position]);
    assert(registered); // checks pause_fences_result with pause_client::check_pause_fences in fenced_timeout::retained_pause::pause_orders_permit_fences_suspend_and_verification

    let mixed: &[AgentStatus] = &[
        AgentStatus::Starting, AgentStatus::Paused, AgentStatus::Stopped, AgentStatus::Paused,
    ];
    let selected = pause_fences(mixed);
    proof {
        assert(mixed@ =~= seq![
            AgentStatus::Starting, AgentStatus::Paused, AgentStatus::Stopped, AgentStatus::Paused,
        ]);
        assert(selected@.contains(1usize) && selected@.contains(3usize));
    }
    assert(!selected@.contains(0usize) && selected@.contains(1usize)
        && !selected@.contains(2usize) && selected@.contains(3usize));
    proof {
        assert forall|i: int| 0 <= i < selected@.len() implies selected@[i] == 1 || selected@[i] == 3 by {
            assert(selected@[i] < 4 && mixed@[selected@[i] as int] is Paused);
        };
        assert(selected@.len() == 2) by {
            let i = choose|i: int| 0 <= i < selected@.len() && selected@[i] == 1;
            let j = choose|j: int| 0 <= j < selected@.len() && selected@[j] == 3;
            assert(i != j);
            if selected@.len() >= 3 {
                assert(selected@[0] < selected@[1] && selected@[1] < selected@[2]);
                assert(false);
            }
        }
        assert(selected@[0] == 1 && selected@[1] == 3);
    }
    assert(selected@ =~= seq![1usize, 3usize]);
}

pub fn check_pause_generation(binding: Option<u64>, claimed: u64) {
    let matches = pause_generation(binding, claimed);
    assert(matches ==> binding == Some(claimed)); // checks pause_generation_result with pause_client::check_pause_generation in fenced_timeout::retained_pause::pause_requires_the_actual_claim
    let accepted = pause_generation(Some(7), 7);
    let absent = pause_generation(None, 7);
    let stale = pause_generation(Some(6), 7);
    assert(accepted && !absent && !stale);
}

pub fn check_pause_cancellation_binding(
    observed: Option<&RuntimeBinding>,
    claimed: u64,
    numbered: &RuntimeBinding,
    unnumbered: &RuntimeBinding,
)
    requires numbered.provision_generation == Some(8), unnumbered.provision_generation is None,
{
    let selected = pause_cancellation_binding(observed, claimed);
    let matching = pause_cancellation_binding(Some(numbered), 8);
    let different = pause_cancellation_binding(Some(numbered), 9);
    let unnumbered = pause_cancellation_binding(Some(unnumbered), 8);
    let absent = pause_cancellation_binding(None, 8);
    let ghost eligible = observed matches Some(binding) && binding.provision_generation == Some(claimed);
    let ghost exact = (selected.is_some() == eligible) && (eligible ==> selected == observed)
        && matching == Some(numbered) && different is None && unnumbered is None && absent is None;
    assert(exact); // checks pause_cancellation_binding_result with pause_client::check_pause_cancellation_binding in fenced_timeout::retained_pause::pause_cancellation_borrows_only_the_original_generation
}

pub fn check_rollback_receiver_scope(entry: OpExecPhase) {
    let carried = rollback_receiver_scope(true, entry, OpExecPhase::FencingRollback);
    assert(carried <==> entry is FencingRollback); // checks rollback_receiver_scope_result with pause_client::check_rollback_receiver_scope in fenced_timeout::retained_pause::a_scoped_pause_confirms_rollback_only_on_the_next_qualified_sweep
    let transitioned = rollback_receiver_scope(true, OpExecPhase::Executing, OpExecPhase::FencingRollback);
    let qualified = rollback_receiver_scope(true, OpExecPhase::FencingRollback, OpExecPhase::FencingRollback);
    let local = rollback_receiver_scope(false, OpExecPhase::Executing, OpExecPhase::FencingRollback);
    assert(!transitioned && qualified && local);
}

pub fn check_effect_with_current_custody<T, Delay, Wake>(observed: Result<T, PhaseBError<Delay, Wake>>) {
    let late = effect_with_current_custody::<u8, u16, u32>(Ok(7), false);
    assert(late == Err(PhaseBError::CustodyLost)); // checks effect_with_current_custody_result with pause_client::check_effect_with_current_custody in fenced_timeout::retained_pause::late_pause_success_cannot_publish_under_lost_custody
    let current = effect_with_current_custody::<u8, u16, u32>(Ok(7), true);
    assert(current == Ok(7u8));
    let ghost original = observed;
    let accepted = effect_with_current_custody(observed, true);
    assert(accepted == original);
}


pub fn check_pause_cancellation_runtime_ready(installed: bool, credential: bool, restoring: bool) {
    let ready = pause_cancellation_runtime_ready(installed, credential, restoring);
    assert(ready ==> credential); // checks pause_cancellation_runtime_ready_result with pause_client::check_pause_cancellation_runtime_ready in fenced_timeout::retained_pause::pause_cancellation_requires_a_serving_runtime
    assert(ready <==> installed && credential && !restoring);
    let serving = pause_cancellation_runtime_ready(true, true, false);
    let waiting_for_credentials = pause_cancellation_runtime_ready(true, false, false);
    let restoring = pause_cancellation_runtime_ready(true, true, true);
    assert(serving && !waiting_for_credentials && !restoring);
}

pub fn check_pause_publication_needs_current_custody(before: SandboxStatus, after: SandboxStatus) {
    let required = pause_publication_needs_current_custody(before, after);
    assert(required ==> before is Pausing && after is Paused); // checks pause_publication_needs_current_custody_result with pause_client::check_pause_publication_needs_current_custody in fenced_timeout::retained_pause::only_pause_completion_needs_the_final_current_custody_check
    let pause = pause_publication_needs_current_custody(SandboxStatus::Pausing, SandboxStatus::Paused);
    let cancelled = pause_publication_needs_current_custody(SandboxStatus::Pausing, SandboxStatus::Active);
    let replay = pause_publication_needs_current_custody(SandboxStatus::Paused, SandboxStatus::Paused);
    assert(pause && !cancelled && !replay);
}

pub fn check_pause_cancellation_snapshot(
    target: &QuiescenceTarget,
    current: &PauseCancellationSnapshot<'_>,
) {
    let accepted = pause_cancellation_snapshot_matches("sandbox", 7, target, current, Some(10));
    let ghost exact = match (target, current.runtime, current.home) {
        (QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity },
            Some(runtime), Some(home)) => {
            current.sandbox@ == "sandbox"@ && current.status is Pausing
                && runtime.id@ == runtime_id@
                && (runtime.boot matches Some(boot) && boot@ == boot_id@)
                && runtime.generation == Some(7) && home@ == home_identity@
        },
        _ => false,
    };
    assert(accepted == exact); // checks pause_cancellation_snapshot_result with pause_client::check_pause_cancellation_snapshot in fenced_timeout::retained_pause::pause_cancellation_snapshot_requires_original_home
    if let QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity } = target {
        let retained = PauseCancellationSnapshot {
            sandbox: "sandbox",
            status: SandboxStatus::Pausing,
            runtime: Some(PauseCancellationRuntime {
                id: runtime_id.as_str(),
                boot: Some(boot_id.as_str()),
                generation: Some(7),
            }),
            home: Some(home_identity.as_str()),
        };
        let current = pause_cancellation_snapshot_matches("sandbox", 7, target, &retained, Some(10));
        let no_time = pause_cancellation_snapshot_matches("sandbox", 7, target, &retained, None);
        let wrong_generation = pause_cancellation_snapshot_matches("sandbox", 8, target, &retained, Some(10));
        assert(current && !no_time && !wrong_generation);
    }
}

pub fn check_pause_publication_receipt(
    receipt: &RuntimeBinding,
    actual: Option<&RuntimeBinding>,
    home: Option<&str>,
    lease: Option<&u64>,
) {
    let admitted = pause_publication_receipt(
        receipt, "home-a", SandboxStatus::Pausing, actual, home, Some(20), lease,
    );
    let ghost expected = if actual matches Some(runtime)
        && exact_runtime_binding_fields(runtime) == exact_runtime_binding_fields(receipt)
        && (home matches Some(path) && path@ == "home-a"@)
    {
        lease
    } else {
        None
    };
    assert(admitted == expected); // checks pause_publication_receipt_result with pause_client::check_pause_publication_receipt in fenced_timeout::retained_pause::pause_publication_requires_the_complete_forward_receipt
    proof { reveal_strlit("home-a"); reveal_strlit("home-b"); }
    let exact = pause_publication_receipt(receipt, "home-a", SandboxStatus::Pausing, Some(receipt), Some("home-a"), Some(20), Some(&7u64));
    let other_home = pause_publication_receipt(receipt, "home-a", SandboxStatus::Pausing, Some(receipt), Some("home-b"), Some(20), Some(&7u64));
    let active = pause_publication_receipt(receipt, "home-a", SandboxStatus::Active, Some(receipt), Some("home-a"), Some(20), Some(&7u64));
    let missing_time = pause_publication_receipt(receipt, "home-a", SandboxStatus::Pausing, Some(receipt), Some("home-a"), None, Some(&7u64));
    assert(exact.is_some() && *exact.unwrap() == 7 && other_home.is_none() && active.is_none() && missing_time.is_none());
}


pub fn check_pause_snapshot_read(
    observed: Result<Option<u64>, bool>,
    retry_delay: u64,
) {
    let actual = pause_snapshot_read::<_, _, _, u8>(observed, retry_delay);
    assert(actual == Err(PhaseBError::CustodyLost) <==> observed == Ok(None)); // checks pause_snapshot_read_result with pause_client::check_pause_snapshot_read in fenced_timeout::retained_pause::pause_snapshot_read_preserves_loaded_row_and_distinguishes_failure
    assert(actual == Err(PhaseBError::RetryAfter(retry_delay)) <==> observed is Err);
    assert(forall|snapshot: u64| actual == Ok(snapshot) <==> observed == Ok(Some(snapshot)));

    let loaded = pause_snapshot_read::<_, bool, _, u8>(Ok(Some(47u64)), 1u64);
    let missing = pause_snapshot_read::<u64, bool, _, u8>(Ok(None), 1u64);
    let failed = pause_snapshot_read::<u64, _, _, u8>(Err(true), 1u64);
    assert(loaded == Ok(47));
    assert(missing == Err(PhaseBError::CustodyLost));
    assert(failed == Err(PhaseBError::RetryAfter(1)));
}

pub fn check_pause_suspend_eligibility(home: Result<(), u64>, generation: Option<u64>, claimed: u64) {
    let selected = pause_suspend_eligibility(home, generation, claimed);
    let eligible = pause_suspend_eligibility::<u64>(Ok(()), Some(8), 8);
    let missing = pause_suspend_eligibility::<u64>(Ok(()), None, 8);
    let stale = pause_suspend_eligibility::<u64>(Ok(()), Some(7), 8);
    let invalid = pause_suspend_eligibility(Err(47u64), Some(7), 8);
    let ghost expected = match home {
        Err(error) => Err(PauseSuspendError::Home(error)),
        Ok(()) => if generation == Some(claimed) {
            Ok(())
        } else {
            Err(PauseSuspendError::CustodyLost)
        },
    };
    let ghost exact = selected == expected
        && eligible == Ok(()) && missing == Err(PauseSuspendError::CustodyLost)
        && stale == Err(PauseSuspendError::CustodyLost) && invalid == Err(PauseSuspendError::Home(47));
    assert(exact); // checks pause_suspend_eligibility_result with pause_client::check_pause_suspend_eligibility in fenced_timeout::retained_pause::pause_suspend_checks_home_before_generation
}

pub fn check_pause_suspend_source(
    binding: &RuntimeBinding,
    observed: Option<&RuntimeBinding>,
    home: Option<&u64>,
) {
    let result = pause_suspend_source(observed, home);
    let both_present = pause_suspend_source(Some(binding), Some(&47u64));
    let both_absent = pause_suspend_source::<u64>(None, None);
    let home_absent = pause_suspend_source::<u64>(Some(binding), None);
    let ghost exact = {
        &&& (result == Err(PauseSuspendSourceError::MissingRuntime) <==> observed is None)
        &&& (result == Err(PauseSuspendSourceError::MissingHome) <==> observed is Some && home is None)
        &&& (result matches Ok((runtime, retained_home)) ==> observed == Some(runtime) && home == Some(retained_home))
        &&& both_present == Ok((binding, &47u64))
        &&& both_absent == Err(PauseSuspendSourceError::MissingRuntime)
        &&& home_absent == Err(PauseSuspendSourceError::MissingHome)
    };
    assert(exact); // checks pause_suspend_source_result with pause_client::check_pause_suspend_source in fenced_timeout::retained_pause::pause_suspend_source_returns_the_original_pair_and_first_refusal
}

}

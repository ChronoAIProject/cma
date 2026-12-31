use cma_operation_runner::fenced_timeout::{
    revive_rules::{
        revive_boot_allowed, revive_continues_image_update, revive_inspection_matches, revive_needs_dispatch_read, revive_original_stop, revive_rollback_claim, revive_rollback_lookup,
        forward_publication, revive_resume_read, revive_resume_route, ReviveResumeRead, ReviveResumeRoute,
        revive_resume_fence, revive_replacement_step, ReviveResumeFence, ReviveReplacementObservation, ReviveReplacementStep,
        revive_rollback_publication, ReviveRollbackBinding, ReviveRollbackParent,
        ReviveRollbackPublication, ReviveRollbackSource,
        ReviveBoot, ReviveInspection, ReviveOriginalStop, ReviveRollbackAction, ReviveRollbackClaim,
    },
    Confirmed, OperationResource,
};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};
use vstd::prelude::*;

verus! {

pub fn check_revive_boot(previous: &str, dispatched: Option<&str>, status: ReviveBoot) {
    let eligible = revive_boot_allowed(Some(previous), dispatched, status);
    assert(eligible ==> status.installation_ready && !status.restore_pending && status.id@ != previous@); // checks revive_boot_result with revive_client::check_revive_boot in fenced_timeout::retained_revive::revive_keeps_the_exact_successor_boot
    assert(eligible && dispatched is Some ==> dispatched->Some_0@ == status.id@);

    let ready = ReviveBoot { id: "new", installation_ready: true, restore_pending: false };
    let fresh = revive_boot_allowed(Some("old"), None, ready);
    let replay = revive_boot_allowed(Some("old"), Some("new"), ready);
    assert(fresh && replay);
    let predecessor = revive_boot_allowed(Some("new"), None, ready);
    let foreign = revive_boot_allowed(Some("old"), Some("other"), ready);
    let restoring = revive_boot_allowed(None, None, ReviveBoot { restore_pending: true, ..ready });
    let missing_installation = revive_boot_allowed(None, None, ReviveBoot { installation_ready: false, ..ready });
    assert(!predecessor && !foreign && !restoring && !missing_installation);
}

pub fn check_revive_dispatch_read(permit: bool, stopped: bool) {
    let read = revive_needs_dispatch_read(permit, stopped);
    assert(permit ==> read); // checks revive_resume_dispatch_read_result with revive_client::check_revive_dispatch_read in fenced_timeout::retained_revive::revive_replays_a_dispatched_boot_without_resuming_again
    assert(!read <==> !permit && stopped);
    let fresh = revive_needs_dispatch_read(false, true);
    let pinned = revive_needs_dispatch_read(true, true);
    let needs_proof = revive_needs_dispatch_read(false, false);
    assert(!fresh && pinned && needs_proof);
}

pub fn check_revive_resume_read(permit: bool, predecessor: Option<bool>) {
    let replay = revive_resume_read(true, None);
    assert(replay is Dispatch); // checks revive_resume_read_result with revive_client::check_revive_resume_read in fenced_timeout::retained_revive::revive_replays_a_dispatched_boot_without_resuming_again
    let first = revive_resume_read(false, None);
    let stopped = revive_resume_read(false, Some(true));
    let unconfirmed = revive_resume_read(false, Some(false));
    let replay_with_stop = revive_resume_read(true, Some(true));
    assert(first is StoppedPredecessor && stopped is SkipDispatch && unconfirmed is Dispatch && replay_with_stop is Dispatch);

    let next = revive_resume_read(permit, predecessor);
    assert((next is StoppedPredecessor) <==> (!permit && predecessor is None));
    assert((next is Dispatch) <==> (permit || predecessor == Some(false)));
    assert((next is SkipDispatch) <==> (!permit && predecessor == Some(true)));
}

pub fn check_revive_resume_route<D>(dispatch: Option<D>) {
    let known = revive_resume_route(Some(7u64));
    assert(known matches ReviveResumeRoute::Inspect(7u64)); // checks revive_resume_route_result with revive_client::check_revive_resume_route in fenced_timeout::retained_revive::revive_replays_a_dispatched_boot_without_resuming_again
    let missing = revive_resume_route::<u64>(None);
    assert(missing is Resume);

    let ghost observed = dispatch;
    let route = revive_resume_route(dispatch);
    assert(match route {
        ReviveResumeRoute::Inspect(retained) => observed == Some(retained),
        ReviveResumeRoute::Resume => observed is None,
    });
}

pub fn check_revive_resume_fence(fenced: bool) {
    let refused = revive_resume_fence(false);
    assert(refused is Yield); // checks revive_resume_fence_result with revive_client::check_revive_resume_fence in fenced_timeout::retained_revive::revive_rollback_refuses_before_later_provider_effects
    let result = revive_resume_fence(fenced);
    assert((result is VerifyOriginal) <==> fenced);
}

pub fn check_revive_replacement_step(permit: u64) {
    let missing = revive_replacement_step::<u64, ()>(ReviveReplacementObservation::Reservation(None));
    assert(missing is Yield); // checks revive_replacement_step_result with revive_client::check_revive_replacement_step in fenced_timeout::retained_revive::revive_rollback_refuses_before_later_provider_effects
    let already = revive_replacement_step::<u64, ()>(ReviveReplacementObservation::InitialStop(Ok(())));
    let pending = revive_replacement_step::<u64, ()>(ReviveReplacementObservation::InitialStop(Err(())));
    let reserved = revive_replacement_step::<u64, ()>(ReviveReplacementObservation::Reservation(Some(permit)));
    let moved = revive_replacement_step::<u64, ()>(ReviveReplacementObservation::Placement { permit, current: false });
    let authorized = revive_replacement_step::<u64, ()>(ReviveReplacementObservation::Placement { permit, current: true });
    assert(already is AlreadyStopped && pending is ReserveSuspend && moved is Yield);
    assert(reserved == ReviveReplacementStep::CheckPlacement(permit));
    assert(authorized == ReviveReplacementStep::StopReplacement(permit));
}

pub fn check_revive_rollback_lookup<P>(permit: P) {
    let stale = revive_rollback_lookup::<u8>(Confirmed::StaleFence);
    assert(stale is Refused); // checks revive_rollback_lookup_result with revive_client::check_revive_rollback_lookup in fenced_timeout::retained_revive::revive_rollback_requires_physical_absence
    let superseded = revive_rollback_lookup::<u8>(Confirmed::Superseded);
    let verified_absent = revive_rollback_lookup::<u8>(Confirmed::Replayed(None));
    assert(superseded is Refused && verified_absent is VerifyOriginal);
    let ghost original = permit;
    let verified = revive_rollback_lookup(Confirmed::Applied(Some(permit)));
    assert(verified matches ReviveRollbackAction::FenceResume(retained) && retained == original);
}

pub fn check_revive_original_stop<E>(error: E) {
    let ghost received = error;
    let refused = revive_original_stop(false, Err(error));
    assert(refused matches ReviveOriginalStop::Refused(retained) && retained == received); // checks revive_original_stop_result with revive_client::check_revive_original_stop in fenced_timeout::retained_revive::revive_rollback_requires_physical_absence
    let confirmed = revive_original_stop::<u8>(false, Ok(()));
    let prior_resume = revive_original_stop(true, Err(7u8));
    assert(confirmed is Verified && prior_resume is VerifyReplacement);
}

pub fn check_revive_rollback_claim(claim: ReviveRollbackClaim) {
    let ghost generation = claim.generation;
    let ghost high_water = claim.high_water;
    let accepted = revive_rollback_claim(claim);
    assert(accepted ==> generation == high_water); // checks revive_rollback_claim_result with revive_client::check_revive_rollback_claim in fenced_timeout::retained_revive::revive_rollback_checks_the_actual_generation_and_restore
    let fixture = ReviveRollbackClaim {
        resource: &OperationResource::Sandbox,
        claimed_sandbox: "sbx_revive", observed_sandbox: "sbx_revive",
        kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::FencingRollback,
        status: SandboxStatus::Reviving, generation: 8, high_water: 8,
        operation: "revive-1", restore: None,
    };
    let pending = ReviveRollbackClaim { restore: Some(("other", false)), ..fixture };
    let permitted = revive_rollback_claim(pending);
    assert(!permitted);
    let own = ReviveRollbackClaim { restore: Some(("revive-1", true)), ..fixture };
    let permitted = revive_rollback_claim(own);
    assert(!permitted);
    let older_completed = ReviveRollbackClaim { restore: Some(("other", true)), ..fixture };
    let permitted = revive_rollback_claim(older_completed);
    assert(permitted);
    let foreign = ReviveRollbackClaim { high_water: 9, ..fixture };
    let permitted = revive_rollback_claim(foreign);
    assert(!permitted);
}


pub fn check_revive_image_update_followup(published: Confirmed<()>, pending_update: Option<bool>) {
    let follow = revive_continues_image_update(published, pending_update);
    assert(pending_update == Some(false) ==> !follow); // checks revive_image_update_followup_result with revive_client::check_revive_image_update_followup in fenced_timeout::retained_revive::revive_checks_followup_after_confirmed_publication
    assert(follow ==> published is Applied || published is Replayed);
    let fresh = revive_continues_image_update(Confirmed::Applied(()), Some(true));
    let skipped_build = revive_continues_image_update(Confirmed::Replayed(()), None);
    let no_update = revive_continues_image_update(Confirmed::Applied(()), Some(false));
    let lost = revive_continues_image_update(Confirmed::StaleFence, Some(true));
    let replaced = revive_continues_image_update(Confirmed::Superseded, None);
    assert(fresh && skipped_build && !no_update && !lost && !replaced);
}


pub fn check_revive_inspection_matches(
    retained: &str, dispatched: &str, sandbox: &str, generation: u64,
    inspected: ReviveInspection,
) {
    let admitted = revive_inspection_matches(retained, dispatched, sandbox, generation, inspected);
    assert(admitted ==> inspected.generation == generation); // checks revive_inspection_matches_result with revive_client::check_revive_inspection_matches in fenced_timeout::retained_revive::revive_replay_requires_exact_inspected_runtime
    assert(admitted ==> inspected.running && inspected.handle@ == retained@
        && inspected.handle@ == dispatched@ && inspected.sandbox@ == sandbox@);
    let exact = ReviveInspection {
        handle: "retained", sandbox: "sbx_revive", generation: 8, running: true,
    };
    let admitted = revive_inspection_matches("retained", "retained", "sbx_revive", 8, exact);
    let stale = ReviveInspection { generation: 7, ..exact };
    let refused = revive_inspection_matches("retained", "retained", "sbx_revive", 8, stale);
    assert(admitted && !refused);
}

pub fn check_forward_publication(before: SandboxStatus, after: SandboxStatus) {
    let selected = forward_publication(before, after);
    let pause = forward_publication(SandboxStatus::Pausing, SandboxStatus::Paused);
    let revive = forward_publication(SandboxStatus::Reviving, SandboxStatus::Active);
    let pause_rollback = forward_publication(SandboxStatus::Pausing, SandboxStatus::Active);
    let revive_rollback = forward_publication(SandboxStatus::Reviving, SandboxStatus::Paused);
    let retry = forward_publication(SandboxStatus::Reviving, SandboxStatus::Reviving);
    assert(((selected matches Some(step) && step is Pause) == (before is Pausing && after is Paused)) && ((selected matches Some(step) && step is Revive) == (before is Reviving && after is Active)) && (pause matches Some(step) && step is Pause) && (revive matches Some(step) && step is Revive) && pause_rollback is None && revive_rollback is None && retry is None); // checks forward_publication_result with revive_client::check_forward_publication in fenced_timeout::retained_revive::only_pause_and_revive_completions_need_forward_write_custody
}

pub fn check_revive_rollback_publication(
    observed: ReviveRollbackParent, confirmed: ReviveRollbackSource, event: Option<u64>,
) {
    let selected = revive_rollback_publication(observed, confirmed, event);
    assert(match selected {
        Some(ReviveRollbackPublication::AdvanceSource(generation)) => {
            generation == confirmed.attempt_generation
                && generation == confirmed.stopped_generation
                && confirmed.binding.generation != Some(generation)
        },
        Some(ReviveRollbackPublication::KeepSource) =>
            confirmed.binding.generation == Some(confirmed.stopped_generation),
        None => true,
    });
    let binding = ReviveRollbackBinding {
        runtime_id: "retained-runtime",
        image: "image:retained",
        boot: Some("retained-boot"),
        generation: Some(7),
        bound_at: "2030-01-01T00:00:00Z",
    };
    let parent = ReviveRollbackParent {
        status: SandboxStatus::Reviving,
        runtime_bound: false,
        updated_at: Some(20),
        binding: Some(binding),
        home: Some("retained-home"),
    };
    let source = ReviveRollbackSource {
        binding,
        home: "retained-home",
        stopped_generation: 7,
        attempt_generation: 9,
    };
    let kept = revive_rollback_publication(parent, source, Some(20));
    let replaced = revive_rollback_publication(
        parent, ReviveRollbackSource { stopped_generation: 9, ..source }, Some(21),
    );
    let foreign = revive_rollback_publication(
        parent, ReviveRollbackSource { stopped_generation: 8, ..source }, Some(21),
    );
    let changed_binding = ReviveRollbackBinding { boot: Some("another-boot"), ..binding };
    let changed_parent = ReviveRollbackParent { binding: Some(changed_binding), ..parent };
    let changed = revive_rollback_publication(changed_parent, source, Some(20));
    let earlier = revive_rollback_publication(parent, source, Some(19));
    proof { reveal_strlit("retained-boot"); reveal_strlit("another-boot"); }
    assert((kept matches Some(ReviveRollbackPublication::KeepSource)) && (replaced matches Some(ReviveRollbackPublication::AdvanceSource(9))) && foreign is None && changed is None && earlier is None); // checks revive_rollback_publication_result with revive_client::check_revive_rollback_publication in fenced_timeout::retained_revive::rollback_publication_rechecks_the_exact_retained_parent
}

}

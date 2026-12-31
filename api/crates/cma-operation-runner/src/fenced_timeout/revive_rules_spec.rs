verus! {

pub open spec fn revive_boot_result(
    predecessor: Option<&str>, dispatched: Option<&str>, observed: ReviveBoot, allowed: bool,
) -> bool {
    allowed <==> (
        observed.installation_ready && !observed.restore_pending
        && !(predecessor matches Some(previous) && previous@ == observed.id@)
        && (dispatched is None || (dispatched matches Some(boot) && boot@ == observed.id@))
    )
}

pub open spec fn revive_resume_dispatch_read_result(
    replay_permit: bool, stopped_predecessor: bool, read: bool,
) -> bool {
    !read <==> (!replay_permit && stopped_predecessor)
}


pub open spec fn revive_resume_read_result(
    replay_permit: bool, stopped_predecessor: Option<bool>, result: ReviveResumeRead,
) -> bool {
    match result {
        ReviveResumeRead::StoppedPredecessor => !replay_permit && stopped_predecessor is None,
        ReviveResumeRead::Dispatch => replay_permit || stopped_predecessor == Some(false),
        ReviveResumeRead::SkipDispatch => !replay_permit && stopped_predecessor == Some(true),
    }
}

pub open spec fn revive_resume_route_result<D>(
    dispatch: Option<D>, result: ReviveResumeRoute<D>,
) -> bool {
    match result {
        ReviveResumeRoute::Inspect(retained) => dispatch == Some(retained),
        ReviveResumeRoute::Resume => dispatch is None,
    }
}

pub open spec fn revive_resume_fence_result(fenced: bool, result: ReviveResumeFence) -> bool {
    (result is VerifyOriginal) <==> fenced
}

pub open spec fn revive_replacement_step_result<P, E>(
    observed: ReviveReplacementObservation<P, E>, result: ReviveReplacementStep<P>,
) -> bool {
    match observed {
        ReviveReplacementObservation::InitialStop(Ok(())) => result is AlreadyStopped,
        ReviveReplacementObservation::InitialStop(Err(_)) => result is ReserveSuspend,
        ReviveReplacementObservation::Reservation(None) => result is Yield,
        ReviveReplacementObservation::Reservation(Some(expected)) =>
            result matches ReviveReplacementStep::CheckPlacement(permit) && permit == expected,
        ReviveReplacementObservation::Placement { current: false, .. } => result is Yield,
        ReviveReplacementObservation::Placement { permit: expected, current: true } =>
            result matches ReviveReplacementStep::StopReplacement(permit) && permit == expected,
    }
}

pub open spec fn revive_rollback_lookup_result<P>(
    lookup: Confirmed<Option<P>>, result: ReviveRollbackAction<P>,
) -> bool {
    match result {
        ReviveRollbackAction::Refused => lookup is StaleFence || lookup is Superseded,
        ReviveRollbackAction::VerifyOriginal => lookup == Confirmed::Applied(None)
            || lookup == Confirmed::Replayed(None),
        ReviveRollbackAction::FenceResume(permit) => lookup == Confirmed::Applied(Some(permit))
            || lookup == Confirmed::Replayed(Some(permit)),
    }
}

pub open spec fn revive_original_stop_result<E>(
    resume_fenced: bool, observed: Result<(), E>, result: ReviveOriginalStop<E>,
) -> bool {
    match observed {
        Ok(()) => result is Verified,
        Err(error) => (resume_fenced && result is VerifyReplacement)
            || (!resume_fenced && (result matches ReviveOriginalStop::Refused(failure) && failure == error)),
    }
}

pub open spec fn revive_rollback_claim_result(claim: ReviveRollbackClaim, result: bool) -> bool {
    let current = claim.resource is Sandbox && claim.claimed_sandbox@ == claim.observed_sandbox@
        && claim.kind is ReviveSandbox && claim.phase is FencingRollback && claim.status is Reviving
        && claim.generation == claim.high_water;
    let allowed_restore = match claim.restore {
        None => true,
        Some((owner, confirmed)) => confirmed && owner@ != claim.operation@,
    };
    result <==> (current && allowed_restore)
}


pub open spec fn revive_image_update_followup_result(
    published: Confirmed<()>, pending_update: Option<bool>, follow: bool,
) -> bool {
    follow <==> (
        !(published is StaleFence || published is Superseded)
        && (pending_update is None || pending_update == Some(true))
    )
}


pub open spec fn revive_inspection_matches_result(
    retained: &str, dispatched: &str, sandbox: &str, generation: u64,
    inspected: ReviveInspection, accepted: bool,
) -> bool {
    accepted <==> (inspected.running
        && (inspected.handle@, inspected.sandbox@, inspected.generation) == (retained@, sandbox@, generation)
        && retained@ == dispatched@)
}

pub open spec fn forward_publication_result(
    before: SandboxStatus, after: SandboxStatus, plan: Option<ForwardPublication>,
) -> bool {
    ((plan matches Some(step) && step is Pause) <==> (before is Pausing && after is Paused))
        && ((plan matches Some(step) && step is Revive) <==> (before is Reviving && after is Active))
}

pub open spec fn revive_rollback_publication_result(
    parent: ReviveRollbackParent, source: ReviveRollbackSource, at: Option<u64>,
    plan: Option<ReviveRollbackPublication>,
) -> bool {
    let expected = source.binding;
    let parent_qualifies = match (parent.binding, parent.home, parent.updated_at, at) {
        (Some(binding), Some(home), Some(updated), Some(event)) => {
            let exact_boot = match (binding.boot, expected.boot) {
                (Some(actual), Some(wanted)) => actual@ == wanted@,
                (None, None) => true,
                _ => false,
            };
            parent.status is Reviving && !parent.runtime_bound && updated <= event
                && home@ == source.home@
                && (binding.runtime_id@, binding.image@, binding.generation, binding.bound_at@)
                    == (expected.runtime_id@, expected.image@, expected.generation, expected.bound_at@)
                && exact_boot
        },
        _ => false,
    };
    let stopped_source = expected.generation == Some(source.stopped_generation);
    let stopped_replacement = source.stopped_generation == source.attempt_generation;
    if parent_qualifies && (stopped_source || stopped_replacement) {
        match plan {
            Some(ReviveRollbackPublication::KeepSource) => stopped_source,
            Some(ReviveRollbackPublication::AdvanceSource(generation)) =>
                !stopped_source && generation == source.stopped_generation,
            None => false,
        }
    } else {
        plan is None
    }
}

}

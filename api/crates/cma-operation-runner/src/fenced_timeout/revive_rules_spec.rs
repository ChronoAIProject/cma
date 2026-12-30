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

}

use cma_types::clock::utc_text_result;
use cma_types::resource_access::has_non_whitespace;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn lifecycle_control(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn lifecycle_has_control(text: Seq<char>) -> bool {
    exists |index: int| 0 <= index < text.len() && lifecycle_control(#[trigger] text[index])
}

pub open spec fn lifecycle_control_text_rule(text: &str, found: bool) -> bool {
    found == lifecycle_has_control(text@)
}

pub open spec fn numbered_lifecycle_inputs_valid(
    lease: &LeaseObservation, home: Option<NumberedLifecycleHome>,
) -> bool {
    let id = lease.id;
    &&& has_non_whitespace(id@) && id.spec_bytes().len() <= 256 && !lifecycle_has_control(id@)
    &&& has_non_whitespace(lease.owner@)
    &&& 1 <= lease.origin <= lease.fence
    &&& lease.deadline_ms > 0 && lease.until_ms > 0
    &&& match home {
        Some(home) => !home.released && home.has_receipt,
        None => false,
    }
}

#[verifier::prophetic]
pub open spec fn numbered_status_observation_defined<F: FnOnce() -> SandboxStatus>(
    lease: &LeaseObservation, home: Option<NumberedLifecycleHome>, status: F,
) -> bool {
    lifecycle_status_defined(numbered_lifecycle_inputs_valid(lease, home), status)
}

#[verifier::prophetic]
pub open spec fn lifecycle_status_defined<F: FnOnce() -> SandboxStatus>(
    needed: bool, status: F,
) -> bool {
    needed ==> {
        &&& status.requires(())
        &&& exists |value: SandboxStatus| #[trigger] status.ensures((), value)
        &&& forall |first: SandboxStatus, second: SandboxStatus|
            #[trigger] status.ensures((), first) && #[trigger] status.ensures((), second)
                ==> first == second
    }
}

#[verifier::prophetic]
pub open spec fn numbered_lifecycle_rule<F: FnOnce() -> SandboxStatus>(
    lease: &LeaseObservation, home: Option<NumberedLifecycleHome>, has_recovery: bool, status: F,
    result: Result<(), SandboxModelError>,
) -> bool {
    let lifecycle_valid = numbered_lifecycle_inputs_valid(lease, home)
        && exists |value: SandboxStatus| #[trigger] status.ensures((), value)
            && (value is Pausing || value is Reviving ==> has_recovery);
    match result {
        Ok(()) => lifecycle_valid,
        Err(SandboxModelError::InvalidValue { field }) =>
            !lifecycle_valid && field@ == "sandbox.lifecycle"@,
        _ => false,
    }
}

pub open spec fn paused_notice_rule(notice: Option<&str>, invalid: bool) -> bool {
    invalid == match notice {
        None => false,
        Some(text) => !has_non_whitespace(text@) || text.spec_bytes().len() > 512 || lifecycle_has_control(text@),
    }
}

pub open spec fn home_recovery_source_invalid(
    result: Result<Option<(String, u64)>, SandboxModelError>,
) -> bool {
    match result {
        Err(SandboxModelError::InvalidValue { field }) => field@ == "sandbox.home_recovery"@,
        _ => false,
    }
}

#[verifier::prophetic]
pub open spec fn recovery_identity_is_defined<A, F: FnOnce(A) -> Option<String>>(
    home: Option<Option<A>>, high_water: u64, identify: F,
) -> bool {
    match home {
        Some(Some(attachment)) if high_water > 0 => {
            &&& identify.requires((attachment,))
            &&& exists |value: Option<String>| #[trigger] identify.ensures((attachment,), value)
            &&& forall |left: Option<String>, right: Option<String>|
                #[trigger] identify.ensures((attachment,), left)
                    && #[trigger] identify.ensures((attachment,), right)
                    ==> left == right
        },
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn home_recovery_source_rule<A, F: FnOnce(A) -> Option<String>>(
    home: Option<Option<A>>, high_water: u64, suspended: Option<u64>, identify: F,
    result: Result<Option<(String, u64)>, SandboxModelError>,
) -> bool {
    match home {
        None => result == Ok(None),
        Some(Some(attachment)) if high_water > 0 => {
            let generation = match suspended {
                Some(recorded) => recorded,
                None => high_water,
            };
            exists |identity: Option<String>| #[trigger] identify.ensures((attachment,), identity)
                && match identity {
                    Some(identity) => result == Ok(Some((identity, generation))),
                    None => home_recovery_source_invalid(result),
                }
        },
        _ => home_recovery_source_invalid(result),
    }
}

pub open spec fn lifecycle_cancellation_rule<Failed, Unpublished, Recovery, Provision>(
    failed_provision: &Option<Failed>,
    unpublished_recovery: &Option<Unpublished>,
    unpublished_recovery_attempted: bool,
    home_recovery: &Option<Recovery>,
    runtime_provision: &Option<Provision>,
    paused_notice: &Option<String>,
) -> bool {
    &&& *failed_provision is None
    &&& *unpublished_recovery is None
    &&& !unpublished_recovery_attempted
    &&& *home_recovery is None
    &&& *runtime_provision is None
    &&& *paused_notice is None
}

pub open spec fn numbered_lease_selection_rule(
    observed: Option<&ActiveOpLease>, numbered: Option<&ActiveOpLease>,
) -> bool {
    match observed {
        Some(lease) if crate::lease::lease_facts(lease).1 is PauseSandbox
            || crate::lease::lease_facts(lease).1 is ReviveSandbox
            || crate::lease::lease_facts(lease).1 is UpdateSandboxImage => numbered == observed,
        _ => numbered is None,
    }
}

pub open spec fn numbered_lease_requirement_rule(status: SandboxStatus, required: bool) -> bool {
    required == (status is Pausing || status is Reviving || status is Rotating)
}

pub open spec fn recovery_attempt_owner_rule(
    attempted: bool, kind: Option<MajorOpKind>, invalid: bool,
) -> bool {
    invalid == (attempted && !(kind is Some && kind->0 is UpdateSandboxImage))
}

#[verifier::prophetic]
pub open spec fn failed_update_lifecycle_rule<F: FnOnce() -> SandboxStatus>(
    failed_at: Option<&str>, status: F, invalid: bool,
) -> bool {
    invalid == (failed_at is Some && status.ensures((), SandboxStatus::Rotating))
}

pub open spec fn lifecycle_authority_rule(
    next_authority: u64, completed: Option<&str>, invalid: bool,
) -> bool {
    invalid == (next_authority == 0 || (completed is Some && utc_text_result(completed->0, None)))
}

#[verifier::prophetic]
pub open spec fn paused_notice_status_rule<F: FnOnce() -> SandboxStatus>(
    notice: Option<&str>, status: F, invalid: bool,
) -> bool {
    let allowed = status.ensures((), SandboxStatus::Pausing)
        || status.ensures((), SandboxStatus::Paused)
        || status.ensures((), SandboxStatus::Reviving)
        || status.ensures((), SandboxStatus::Rotating);
    invalid == (notice is Some && !allowed)
}

pub open spec fn paused_evidence_rule(
    status: SandboxStatus, has_checkpoint: bool, has_recovery: bool, missing: bool,
) -> bool {
    missing == (status is Paused && !has_checkpoint && !has_recovery)
}

#[verifier::prophetic]
pub open spec fn home_recovery_context_rule<F: FnOnce() -> SandboxStatus>(
    numbered: Option<MajorOpKind>, interrupted: bool, unpublished: bool, attempted: bool,
    resume_pause: bool, status: F, invalid: bool,
) -> bool {
    let allowed = numbered is Some || status.ensures((), SandboxStatus::Paused);
    let resumable = (numbered is Some && numbered->0 is ReviveSandbox && interrupted)
        || (numbered is Some && numbered->0 is UpdateSandboxImage && (unpublished || attempted));
    invalid == (!allowed || (resume_pause && !resumable))
}

#[verifier::prophetic]
pub open spec fn lifecycle_boolean_observation_defined<F: FnOnce() -> bool>(
    needed: bool, observe: F,
) -> bool {
    needed ==> {
        &&& observe.requires(())
        &&& observe.ensures((), true) != observe.ensures((), false)
    }
}

#[verifier::prophetic]
pub open spec fn released_home_observations_defined<S: FnOnce() -> SandboxStatus, R: FnOnce() -> bool>(
    first: SandboxStatus, status: S, runtime_absent: R,
) -> bool {
    let observe_status = !(first is Retiring || first is Retired);
    lifecycle_status_defined(observe_status, status)
        && lifecycle_boolean_observation_defined(
            observe_status && status.ensures((), SandboxStatus::Failed), runtime_absent,
        )
}

#[verifier::prophetic]
pub open spec fn released_home_rule<S: FnOnce() -> SandboxStatus, R: FnOnce() -> bool>(
    first: SandboxStatus, has_receipt: bool, has_native_pool: bool, status: S, runtime_absent: R,
    allowed: bool,
) -> bool {
    allowed == (first is Retiring || first is Retired
        || (status.ensures((), SandboxStatus::Failed) && runtime_absent.ensures((), true)
            && !has_receipt && !has_native_pool))
}

#[verifier::prophetic]
pub open spec fn home_custody_observations_defined<A: FnOnce() -> bool, S: FnOnce() -> SandboxStatus>(
    has_runtime: bool, released: bool, released_allowed: bool, attachment_absent: A, status: S,
) -> bool {
    lifecycle_boolean_observation_defined(has_runtime, attachment_absent)
        && lifecycle_status_defined(
            !(has_runtime && attachment_absent.ensures((), true)) && !(released && !released_allowed),
            status,
        )
}

#[verifier::prophetic]
pub open spec fn retained_home_custody_rule<A: FnOnce() -> bool, S: FnOnce() -> SandboxStatus>(
    has_runtime: bool, released: bool, released_allowed: bool, attachment_absent: A, status: S,
    invalid: bool,
) -> bool {
    invalid == ((has_runtime && attachment_absent.ensures((), true))
        || (released && !released_allowed)
        || (!released && status.ensures((), SandboxStatus::Retired)))
}

#[verifier::prophetic]
pub open spec fn lifecycle_source_is_defined<V: FnOnce() -> Result<(), SandboxModelError>>(validate: V) -> bool {
    &&& validate.requires(())
    &&& exists|answer: Result<(), SandboxModelError>| #[trigger] validate.ensures((), answer)
    &&& forall|first: Result<(), SandboxModelError>, second: Result<(), SandboxModelError>|
        #[trigger] validate.ensures((), first) && #[trigger] validate.ensures((), second) ==> first == second
}

#[verifier::prophetic]
pub open spec fn lifecycle_sources_defined<
    Restore: FnOnce() -> Result<(), SandboxModelError>,
    Archive: FnOnce() -> Result<(), SandboxModelError>,
    Image: FnOnce() -> Result<(), SandboxModelError>,
    Custom: FnOnce() -> Result<(), SandboxModelError>,
    Suspended: FnOnce() -> Result<(), SandboxModelError>,
>(restore: Restore, archive: Archive, image: Image, custom: Custom, suspended: Suspended) -> bool {
    let restored = restore.ensures((), Ok(()));
    let archived = restored && archive.ensures((), Ok(()));
    let identified = archived && image.ensures((), Ok(()));
    let customized = identified && custom.ensures((), Ok(()));
    &&& lifecycle_source_is_defined(restore)
    &&& (restored ==> lifecycle_source_is_defined(archive))
    &&& (archived ==> lifecycle_source_is_defined(image))
    &&& (identified ==> lifecycle_source_is_defined(custom))
    &&& (customized ==> lifecycle_source_is_defined(suspended))
}

#[verifier::prophetic]
pub open spec fn lifecycle_source_validation_rule<
    Restore: FnOnce() -> Result<(), SandboxModelError>,
    Archive: FnOnce() -> Result<(), SandboxModelError>,
    Image: FnOnce() -> Result<(), SandboxModelError>,
    Custom: FnOnce() -> Result<(), SandboxModelError>,
    Suspended: FnOnce() -> Result<(), SandboxModelError>,
>(restore: Restore, archive: Archive, image: Image, custom: Custom, suspended: Suspended,
    result: Result<(), SandboxModelError>,
) -> bool {
    let restored = restore.ensures((), Ok(()));
    let archived = restored && archive.ensures((), Ok(()));
    let identified = archived && image.ensures((), Ok(()));
    let customized = identified && custom.ensures((), Ok(()));
    ||| result is Err && restore.ensures((), result)
    ||| restored && result is Err && archive.ensures((), result)
    ||| archived && result is Err && image.ensures((), result)
    ||| identified && result is Err && custom.ensures((), result)
    ||| customized && suspended.ensures((), result)
}

#[verifier::prophetic]
pub open spec fn lifecycle_record_check_defined<'a, Record, Validate: FnOnce(&'a Record) -> Result<(), SandboxModelError>>(
    record: &'a Record, validate: Validate,
) -> bool {
    let args = (record,);
    &&& validate.requires(args)
    &&& exists|answer: Result<(), SandboxModelError>| #[trigger] validate.ensures(args, answer)
    &&& forall|first: Result<(), SandboxModelError>, second: Result<(), SandboxModelError>|
        #[trigger] validate.ensures(args, first) && #[trigger] validate.ensures(args, second) ==> first == second
}

#[verifier::prophetic]
pub open spec fn recovery_checks_defined<
    'a, Failed, Unpublished,
    FailedCheck: FnOnce(&'a Failed) -> Result<(), SandboxModelError>,
    UnpublishedCheck: FnOnce(&'a Unpublished) -> Result<(), SandboxModelError>,
>(
    failed: Option<&'a Failed>, validate_failed: FailedCheck,
    unpublished: Option<&'a Unpublished>, validate_unpublished: UnpublishedCheck,
) -> bool {
    &&& (failed is Some ==> lifecycle_record_check_defined(failed->0, validate_failed))
    &&& (unpublished is Some && (failed is None || validate_failed.ensures((failed->0,), Ok(())))
        ==> lifecycle_record_check_defined(unpublished->0, validate_unpublished))
}

#[verifier::prophetic]
pub open spec fn retained_recovery_checks_rule<
    'a, Failed, Unpublished,
    FailedCheck: FnOnce(&'a Failed) -> Result<(), SandboxModelError>,
    UnpublishedCheck: FnOnce(&'a Unpublished) -> Result<(), SandboxModelError>,
>(
    failed: Option<&'a Failed>, validate_failed: FailedCheck,
    unpublished: Option<&'a Unpublished>, validate_unpublished: UnpublishedCheck,
    attempted: bool, kind: Option<MajorOpKind>, result: Result<(), SandboxModelError>,
) -> bool {
    if failed is Some && !validate_failed.ensures((failed->0,), Ok(())) {
        result is Err && validate_failed.ensures((failed->0,), result)
    } else if unpublished is Some && !validate_unpublished.ensures((unpublished->0,), Ok(())) {
        result is Err && validate_unpublished.ensures((unpublished->0,), result)
    } else if attempted && !(kind is Some && kind->0 is UpdateSandboxImage) {
        result == Err(SandboxModelError::InvalidValue { field: "sandbox.lifecycle" })
    } else {
        result == Ok(())
    }
}

#[verifier::prophetic]
pub open spec fn retained_update_inputs_defined<
    'a, Update, Request, Transition,
    UpdateCheck: FnOnce(&'a Update) -> Result<(), SandboxModelError>,
    Status: FnOnce() -> SandboxStatus,
    TransitionCheck: FnOnce(&'a Transition, &'a Request) -> Result<(), SandboxModelError>,
>(
    update: &'a Update, validate_update: UpdateCheck,
    request: Option<RetainedUpdateRequest<'a, Request, Transition>>,
    status: Status, validate_transition: TransitionCheck,
) -> bool {
    let valid_update = validate_update.ensures((update,), Ok(()));
    let observe_status = valid_update && request is Some && request->0.failed_at is Some;
    let check_transition = valid_update && request is Some && request->0.transition is Some
        && !(observe_status && status.ensures((), SandboxStatus::Rotating));
    &&& lifecycle_record_check_defined(update, validate_update)
    &&& lifecycle_status_defined(observe_status, status)
    &&& (check_transition ==> {
        let args = (request->0.transition->0, request->0.request);
        &&& validate_transition.requires(args)
        &&& exists|answer: Result<(), SandboxModelError>| #[trigger] validate_transition.ensures(args, answer)
        &&& forall|first: Result<(), SandboxModelError>, second: Result<(), SandboxModelError>|
            #[trigger] validate_transition.ensures(args, first)
                && #[trigger] validate_transition.ensures(args, second) ==> first == second
    })
}

#[verifier::prophetic]
pub open spec fn retained_update_order_rule<
    'a, Update, Request, Transition,
    UpdateCheck: FnOnce(&'a Update) -> Result<(), SandboxModelError>,
    Status: FnOnce() -> SandboxStatus,
    TransitionCheck: FnOnce(&'a Transition, &'a Request) -> Result<(), SandboxModelError>,
>(
    update: &'a Update, validate_update: UpdateCheck,
    request: Option<RetainedUpdateRequest<'a, Request, Transition>>,
    status: Status, validate_transition: TransitionCheck, result: Result<(), SandboxModelError>,
) -> bool {
    if !validate_update.ensures((update,), Ok(())) {
        result is Err && validate_update.ensures((update,), result)
    } else if request is Some && request->0.failed_at is Some && status.ensures((), SandboxStatus::Rotating) {
        result == Err(SandboxModelError::InvalidValue { field: "sandbox.lifecycle" })
    } else if request is Some && request->0.transition is Some {
        validate_transition.ensures((request->0.transition->0, request->0.request), result)
    } else {
        result == Ok(())
    }
}

#[verifier::prophetic]
pub open spec fn lifecycle_retained_records_defined<
    'a, Interruption, Checkpoint, Home,
    InterruptionCheck: FnOnce(&'a Interruption) -> Result<(), SandboxModelError>,
    CheckpointCheck: FnOnce(&'a Checkpoint) -> Result<(), SandboxModelError>,
    HomeCheck: FnOnce(&'a Home) -> Result<(), SandboxModelError>,
>(
    interruption: Option<&'a Interruption>, validate_interruption: InterruptionCheck,
    checkpoint: Option<&'a Checkpoint>, validate_checkpoint: CheckpointCheck,
    home: Option<&'a Home>, validate_home: HomeCheck,
) -> bool {
    let interruption_ok = interruption is None || validate_interruption.ensures((interruption->0,), Ok(()));
    let checkpoint_ok = checkpoint is None || validate_checkpoint.ensures((checkpoint->0,), Ok(()));
    &&& (interruption is Some ==> lifecycle_record_check_defined(interruption->0, validate_interruption))
    &&& (interruption_ok && checkpoint is Some ==> lifecycle_record_check_defined(checkpoint->0, validate_checkpoint))
    &&& (interruption_ok && checkpoint_ok && home is Some ==> lifecycle_record_check_defined(home->0, validate_home))
}

#[verifier::prophetic]
pub open spec fn lifecycle_retained_records_rule<
    'a, Interruption, Checkpoint, Home,
    InterruptionCheck: FnOnce(&'a Interruption) -> Result<(), SandboxModelError>,
    CheckpointCheck: FnOnce(&'a Checkpoint) -> Result<(), SandboxModelError>,
    HomeCheck: FnOnce(&'a Home) -> Result<(), SandboxModelError>,
>(
    interruption: Option<&'a Interruption>, validate_interruption: InterruptionCheck,
    checkpoint: Option<&'a Checkpoint>, validate_checkpoint: CheckpointCheck,
    home: Option<&'a Home>, validate_home: HomeCheck, result: Result<(), SandboxModelError>,
) -> bool {
    if interruption is Some && !validate_interruption.ensures((interruption->0,), Ok(())) {
        result is Err && validate_interruption.ensures((interruption->0,), result)
    } else if checkpoint is Some && !validate_checkpoint.ensures((checkpoint->0,), Ok(())) {
        result is Err && validate_checkpoint.ensures((checkpoint->0,), result)
    } else if home is Some {
        validate_home.ensures((home->0,), result)
    } else {
        result == Ok(())
    }
}

#[verifier::prophetic]
pub open spec fn lifecycle_validation_tail_defined<
    'a, Home,
    HomeCheck: FnOnce(&'a Home) -> Result<(), SandboxModelError>,
    Checkpoints: FnOnce() -> Result<(), SandboxModelError>,
    Rotation: FnOnce() -> Result<(), SandboxModelError>,
    NoticeStatus: FnOnce() -> SandboxStatus,
    EvidenceStatus: FnOnce() -> SandboxStatus,
>(
    home: Option<&'a Home>, validate_home: HomeCheck, stored: &LifecycleValidationTail<'_>,
    validate_checkpoints: Checkpoints, validate_rotation: Rotation,
    notice_status: NoticeStatus, evidence_status: EvidenceStatus,
) -> bool {
    let home_ok = home is None || validate_home.ensures((home->0,), Ok(()));
    let authority_ok = home_ok && lifecycle_authority_rule(stored.next_authority, stored.completed_at, false);
    let checkpoints_ok = authority_ok && validate_checkpoints.ensures((), Ok(()));
    let rotation_ok = checkpoints_ok && validate_rotation.ensures((), Ok(()));
    let notice_ok = rotation_ok && paused_notice_rule(stored.notice, false);
    &&& (home is Some ==> lifecycle_record_check_defined(home->0, validate_home))
    &&& (authority_ok ==> lifecycle_source_is_defined(validate_checkpoints))
    &&& (checkpoints_ok ==> lifecycle_source_is_defined(validate_rotation))
    &&& lifecycle_status_defined(notice_ok && stored.notice is Some, notice_status)
    &&& lifecycle_status_defined(notice_ok && paused_notice_status_rule(stored.notice, notice_status, false), evidence_status)
}

#[verifier::prophetic]
pub open spec fn lifecycle_validation_tail_rule<
    'a, Home,
    HomeCheck: FnOnce(&'a Home) -> Result<(), SandboxModelError>,
    Checkpoints: FnOnce() -> Result<(), SandboxModelError>,
    Rotation: FnOnce() -> Result<(), SandboxModelError>,
    NoticeStatus: FnOnce() -> SandboxStatus,
    EvidenceStatus: FnOnce() -> SandboxStatus,
>(
    home: Option<&'a Home>, validate_home: HomeCheck, stored: &LifecycleValidationTail<'_>,
    validate_checkpoints: Checkpoints, validate_rotation: Rotation,
    notice_status: NoticeStatus, evidence_status: EvidenceStatus,
    result: Result<(), SandboxModelError>,
) -> bool {
    let invalid = Err(SandboxModelError::InvalidValue { field: "sandbox.lifecycle" });
    if home is Some && !validate_home.ensures((home->0,), Ok(())) {
        result is Err && validate_home.ensures((home->0,), result)
    } else if lifecycle_authority_rule(stored.next_authority, stored.completed_at, true) {
        result == invalid
    } else if !validate_checkpoints.ensures((), Ok(())) {
        result is Err && validate_checkpoints.ensures((), result)
    } else if !validate_rotation.ensures((), Ok(())) {
        result is Err && validate_rotation.ensures((), result)
    } else if paused_notice_rule(stored.notice, true)
        || paused_notice_status_rule(stored.notice, notice_status, true) {
        result == invalid
    } else {
        exists |status: SandboxStatus| #[trigger] evidence_status.ensures((), status)
            && (if paused_evidence_rule(status, stored.has_checkpoint, stored.has_recovery, true) {
                result == invalid
            } else {
                result == Ok(())
            })
    }
}


#[verifier::prophetic]
pub open spec fn lifecycle_validation_order_defined<
    'a, Update,
    Numbered: FnOnce(&'a ActiveOpLease) -> Result<(), SandboxModelError>,
    Sources: FnOnce() -> Result<(), SandboxModelError>,
    Recovery: FnOnce() -> Result<(), SandboxModelError>,
    UpdateCheck: FnOnce(&'a Update) -> Result<(), SandboxModelError>,
    Retained: FnOnce() -> Result<(), SandboxModelError>,
    Tail: FnOnce() -> Result<(), SandboxModelError>,
>(
    status: SandboxStatus, numbered: Option<&'a ActiveOpLease>, check_numbered: Numbered,
    sources: Sources, recovery: Recovery, update: Option<&'a Update>, validate_update: UpdateCheck,
    retained: Retained, tail: Tail,
) -> bool {
    let needs_numbered = numbered_lease_requirement_rule(status, true);
    let numbered_ok = !needs_numbered || (numbered is Some && check_numbered.ensures((numbered->0,), Ok(())));
    let sources_ok = numbered_ok && sources.ensures((), Ok(()));
    let recovery_ok = sources_ok && recovery.ensures((), Ok(()));
    let update_ok = recovery_ok && (update is None || validate_update.ensures((update->0,), Ok(())));
    let retained_ok = update_ok && retained.ensures((), Ok(()));
    &&& (needs_numbered && numbered is Some ==> lifecycle_record_check_defined(numbered->0, check_numbered))
    &&& (numbered_ok ==> lifecycle_source_is_defined(sources))
    &&& (sources_ok ==> lifecycle_source_is_defined(recovery))
    &&& (recovery_ok && update is Some ==> lifecycle_record_check_defined(update->0, validate_update))
    &&& (update_ok ==> lifecycle_source_is_defined(retained))
    &&& (retained_ok ==> lifecycle_source_is_defined(tail))
}

#[verifier::prophetic]
pub open spec fn lifecycle_validation_order_rule<
    'a, Update,
    Numbered: FnOnce(&'a ActiveOpLease) -> Result<(), SandboxModelError>,
    Sources: FnOnce() -> Result<(), SandboxModelError>,
    Recovery: FnOnce() -> Result<(), SandboxModelError>,
    UpdateCheck: FnOnce(&'a Update) -> Result<(), SandboxModelError>,
    Retained: FnOnce() -> Result<(), SandboxModelError>,
    Tail: FnOnce() -> Result<(), SandboxModelError>,
>(
    status: SandboxStatus, numbered: Option<&'a ActiveOpLease>, check_numbered: Numbered,
    sources: Sources, recovery: Recovery, update: Option<&'a Update>, validate_update: UpdateCheck,
    retained: Retained, tail: Tail,
    result: Result<(), SandboxModelError>,
) -> bool {
    let needs_numbered = numbered_lease_requirement_rule(status, true);
    if needs_numbered && numbered is None {
        result == Err(SandboxModelError::InvalidValue { field: "sandbox.lifecycle" })
    } else if needs_numbered && !check_numbered.ensures((numbered->0,), Ok(())) {
        result is Err && check_numbered.ensures((numbered->0,), result)
    } else if !sources.ensures((), Ok(())) {
        result is Err && sources.ensures((), result)
    } else if !recovery.ensures((), Ok(())) {
        result is Err && recovery.ensures((), result)
    } else if update is Some && !validate_update.ensures((update->0,), Ok(())) {
        result is Err && validate_update.ensures((update->0,), result)
    } else if !retained.ensures((), Ok(())) {
        result is Err && retained.ensures((), result)
    } else {
        tail.ensures((), result)
    }
}

}

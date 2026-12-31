verus! {

pub open spec fn floor_load_step_rule(observed: FloorMetadata, not_found: u32, step: FloorLoadStep) -> bool {
    &&& (step is ReadMarker) <==> (observed matches FloorMetadata::Found { directory, symlink } && directory && !symlink)
    &&& (step is CheckLegacyMarker) <==> (observed matches FloorMetadata::Error(kind) && kind == not_found)
}

pub open spec fn absent_floor_legacy_rule(observed: FloorMetadata, not_found: u32, legacy: bool) -> bool {
    legacy <==> (observed matches FloorMetadata::Error(kind) && kind == not_found)
}

pub open spec fn floor_marker_step_rule(observed: FloorMetadata, not_found: u32, step: FloorMarkerStep) -> bool {
    &&& (step is Read) <==> (observed is Found)
    &&& (step is WriteAndSyncParent) <==> (observed matches FloorMetadata::Error(kind) && kind == not_found)
}

pub open spec fn floor_publish_outcome_rule<T, E>(
    result: Result<(), E>, temporary: T, step: FloorPublication<T, E>,
) -> bool {
    &&& (step is Keep) <==> result is Ok
    &&& step matches FloorPublication::RemovePending(pending, error) ==> pending == temporary
        && (result matches Err(original) && error == original)
}

pub open spec fn floor_state_after_write_rule<T, E>(
    result: Result<(), E>, record: T, next: FloorStateAfterWrite<T>,
) -> bool {
    &&& (next is Poison) <==> result is Err
    &&& next matches FloorStateAfterWrite::Commit { record: committed, legacy_closed }
        ==> committed == record && legacy_closed
}

pub open spec fn poison_floor_state_rule<D>(plan: PoisonFloor<D>) -> bool {
    plan.poisoned && plan.legacy_closed && plan.deadline is None
}

pub open spec fn desktop_registration_owner_rule<T>(offered: Option<T>, allowed: Result<T, ()>) -> bool {
    &&& (allowed is Err) <==> offered is None
    &&& allowed matches Ok(owner) ==> offered == Some(owner)
}

pub open spec fn desktop_control_event_rule<T>(event: DesktopControlEvent<T>, step: DesktopControlStep<T>) -> bool {
    &&& (step is Refuse) <==> (event is Deadline)
    &&& (step is ObserveAgain) <==> (event is StateChanged)
    &&& step matches DesktopControlStep::ConfirmAndReturn(value)
        ==> (event matches DesktopControlEvent::Operation(actual) && value == actual)
}

pub open spec fn confirm_deadline_step_rule(
    challenge_ns: Option<u128>, mode: ConfirmMode, step: ConfirmDeadlineStep,
) -> bool {
    let live = challenge_ns matches Some(nanos) && nanos > 0;
    &&& (step is Refuse) <==> !live
    &&& (step is CheckPriorLease) <==> live && mode is Renewal
}

pub open spec fn confirm_drain_prior_rule(mode: ConfirmMode, drains: bool) -> bool {
    drains <==> (mode is Fresh)
}

pub open spec fn confirm_reservation_rule(mode: ConfirmMode, reserved: bool, retain: bool) -> bool {
    retain <==> (reserved && mode is Renewal)
}

pub open spec fn desktop_registration_rule<T>(
    owner: Option<T>, revision: u64, reserved: bool, step: DesktopRegistration<T>,
) -> bool {
    &&& (step is Refuse) <==> (owner is None || reserved)
    &&& step matches DesktopRegistration::Reserve { owner: observed, revision: selected }
        ==> owner == Some(observed) && revision == selected
}

pub open spec fn desktop_owned_completion_rule<T>(
    owner: Option<T>, registered: u64, revision: u64, active: bool,
) -> bool {
    active <==> owner is Some && registered == revision
}

pub open spec fn desktop_floor_file_rule<T>(opened: T, regular: bool, file: Option<T>) -> bool {
    &&& (file is Some) <==> regular
    &&& file matches Some(retained) ==> retained == opened
}

pub open spec fn desktop_pending_floor_rule<P, F>(
    created: Result<F, u32>, path: P, occupied: u32, step: DesktopPendingFloor<P, F>,
) -> bool {
    &&& (step is Retry) <==> (created matches Err(kind) && kind == occupied)
    &&& (step is Refuse) <==> (created matches Err(kind) && kind != occupied)
    &&& step matches DesktopPendingFloor::Use(selected, opened)
        ==> selected == path && (created matches Ok(file) && opened == file)
}

}

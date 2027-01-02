use cma_sandbox_domain::lease::lease_facts;

verus! {

pub open spec fn retirement_sweep_result<Sandbox, Owner, Error>(
    observed: RetirementObservation<'_, Sandbox, Owner, Error>,
    action: &RetirementAction<'_, Sandbox, Owner, Error>,
) -> bool {
    match observed {
        RetirementObservation::Discovered { sandbox, owner, lease, needs_operator_seal } => {
            let selected_target = match action {
                RetirementAction::Seal(target) | RetirementAction::Publish(target) => Some(target),
                RetirementAction::Refused(_) => None,
            };
            &&& (action is Seal) == needs_operator_seal
            &&& (action is Publish) == !needs_operator_seal
            &&& (selected_target matches Some(target)
                && target.sandbox == sandbox
                && target.owner == owner
                && target.operation_id@ == lease_facts(lease).0
                && target.write_fence == lease_facts(lease).2)
        },
        RetirementObservation::SealReturned { target, result } => {
            &&& (action matches RetirementAction::Publish(pinned) && *pinned == target)
                == (result is Ok)
            &&& (action matches RetirementAction::Refused(error)
                && result == Err(*error)) == (result is Err)
        },
    }
}

pub open spec fn retirement_progress_result<E>(
    page: Result<usize, E>,
    publication: Result<RetirementPublication, E>,
    progress: Result<usize, E>,
) -> bool {
    match progress {
        Err(error) => page == Err(error) || (page is Ok && publication == Err(error)),
        Ok(completed) => {
            &&& page is Ok && publication is Ok
            &&& completed as int == if publication matches Ok(RetirementPublication::Retired { .. })
                    && page->Ok_0 < usize::MAX {
                page->Ok_0 as int + 1
            } else {
                page->Ok_0 as int
            }
        },
    }
}

pub open spec fn retirement_publication_source_result(
    fence: RetirementFence,
    lease: Option<&ActiveOpLease>,
    status: SandboxStatus,
    operation: &str,
    source: &RetirementPublicationSource<'_>,
) -> bool {
    let bound = fence is Current && lease is Some
        && lease_facts(lease->0).1 is RetireSandbox
        && lease_facts(lease->0).0 == operation@;
    match source {
        RetirementPublicationSource::StaleFence => fence is Stale,
        RetirementPublicationSource::Superseded =>
            !(fence is Stale || (bound && (status is Retiring || status is Retired))),
        RetirementPublicationSource::Retiring(actual) =>
            bound && status is Retiring && lease == Some(*actual),
        RetirementPublicationSource::Retired(actual) =>
            bound && status is Retired && lease == Some(*actual),
    }
}

pub open spec fn retirement_finality_result(
    observed: RetirementFinality,
    step: RetirementFinalityAction,
) -> bool {
    let debts_clear = observed.debts_closed matches Some(closed) && closed;
    let pool_clear = observed.pool_cleanup_pending matches Some(pending) && !pending;
    let archive_clear = observed.archive_pending matches Some(pending) && !pending;
    let debts_blocked = observed.debts_closed matches Some(closed) && !closed;
    let pool_blocked = observed.pool_cleanup_pending matches Some(pending) && pending;
    let archive_blocked = observed.archive_pending matches Some(pending) && pending;
    match step {
        RetirementFinalityAction::ReadDebts => observed.debts_closed is None,
        RetirementFinalityAction::ReadPoolCleanup => debts_clear && observed.pool_cleanup_pending is None,
        RetirementFinalityAction::ReadArchive => debts_clear && pool_clear && observed.archive_pending is None,
        RetirementFinalityAction::WriteRetired => debts_clear && pool_clear && archive_clear,
        RetirementFinalityAction::Pending =>
            debts_blocked || (debts_clear && pool_blocked) || (debts_clear && pool_clear && archive_blocked),
    }
}

pub open spec fn retirement_readback_result(
    expected: RetirementIdentity<'_>,
    purge_after: &str,
    observed: RetirementIdentity<'_>,
    status: SandboxStatus,
    stored_purge_after: Option<&str>,
    matched: bool,
) -> bool {
    matched == (status is Retired
        && (observed.sandbox@, observed.owner@, observed.operation@, observed.write_fence)
            == (expected.sandbox@, expected.owner@, expected.operation@, expected.write_fence)
        && stored_purge_after is Some && stored_purge_after->0@ == purge_after@)
}

pub open spec fn retirement_seal_result<E>(
    observed: RetirementSealObservation<'_, E>,
    action: RetirementSealAction,
) -> bool {
    let receipt = observed.prefix.receipt;
    let parent = observed.prefix.parent;
    let lineage = (receipt.sandbox@, receipt.owner@, receipt.operation@)
        == (parent.sandbox@, parent.owner@, parent.operation@)
        && observed.prefix.kind is RetireSandbox
        && 1 <= receipt.write_fence <= parent.write_fence;
    let bound_origin = observed.origin == Some(receipt.write_fence);
    let released = observed.slot_released matches Some(Ok(released)) && released;
    match action {
        RetirementSealAction::ReadOrigin => lineage && observed.origin is None,
        RetirementSealAction::ReadSlotRelease => lineage && bound_origin && observed.slot_released is None,
        RetirementSealAction::ReadExpectedDebts => lineage && bound_origin && released,
        RetirementSealAction::Refused => !lineage || (observed.origin is Some && !bound_origin)
            || (bound_origin && observed.slot_released is Some && !released),
    }
}

pub open spec fn retirement_sweep_gate_result<Store, Slot>(
    stage: RetirementSweepStage<Store, Slot>,
    action: &RetirementSweepAction<Store, Slot>,
) -> bool {
    match stage {
        RetirementSweepStage::Registration(store) => match store {
            Some(store) => action matches RetirementSweepAction::ReadPage(selected) && *selected == store,
            None => action is Finish,
        },
        RetirementSweepStage::PageRows(rows) => (action is ReadPolicy && rows > 0)
            || (action is Finish && rows == 0),
        RetirementSweepStage::Row { placement, reservation } => {
            let eligible = placement matches Some(accepted) && accepted;
            match action {
                RetirementSweepAction::ReserveSlot => eligible && reservation is None,
                RetirementSweepAction::ExecuteRow(slot) => eligible && reservation == Some(Some(*slot)),
                RetirementSweepAction::SkipRow => !eligible || reservation == Some(None),
                _ => action is SkipRow,
            }
        },
    }
}

pub open spec fn retirement_cursor_result<Cursor>(
    cursor: Option<RetirementCursor<'_, Cursor>>,
    current_revision: u64,
    result: Option<&Cursor>,
) -> bool {
    match result {
        Some(selected) => cursor matches Some(stored)
            && stored.placement_revision == current_revision && selected == stored.cursor,
        None => !(cursor matches Some(stored) && stored.placement_revision == current_revision),
    }
}

pub open spec fn retirement_terminal_result<Parent>(
    stage: RetirementTerminalStage<'_, Parent>,
    action: &RetirementTerminalAction<'_, Parent>,
) -> bool {
    match action {
        RetirementTerminalAction::CheckParent(parent) =>
            stage == RetirementTerminalStage::Parent(Some(*parent)),
        RetirementTerminalAction::Superseded =>
            stage == RetirementTerminalStage::Parent(None)
            || stage == RetirementTerminalStage::Written(RetirementFence::Superseded),
        RetirementTerminalAction::MissingDeadline => stage == RetirementTerminalStage::Replay(None),
        RetirementTerminalAction::Replay(deadline) =>
            stage == RetirementTerminalStage::Replay(Some(*deadline)),
        RetirementTerminalAction::StaleFence =>
            stage == RetirementTerminalStage::Written(RetirementFence::Stale),
        RetirementTerminalAction::RecordEvent =>
            stage == RetirementTerminalStage::Written(RetirementFence::Current),
        RetirementTerminalAction::ReadEnd(deadline) =>
            stage matches RetirementTerminalStage::Uncertain(RetirementPublication::Retired { purge_after })
                && deadline@ == purge_after@,
        RetirementTerminalAction::CheckReadback(parent) =>
            stage == RetirementTerminalStage::Readback(Some(*parent)),
        RetirementTerminalAction::Unconfirmed =>
            stage == RetirementTerminalStage::Readback(None)
            || (stage matches RetirementTerminalStage::Uncertain(result) && !(result is Retired)),
    }
}

pub open spec fn retirement_write_result(
    sandbox: &str,
    write_fence: u64,
    previous_revision: i64,
    at: &str,
    purge_after: &str,
    plan: &Option<RetirementWrite<'_>>,
) -> bool {
    match plan {
        Some(write) => write.revision as int == previous_revision as int + 1
            && write.sandbox == sandbox && write.write_fence == write_fence
            && write.from is Retiring && write.to is Retired
            && write.at == at && write.purge_after == purge_after,
        None => previous_revision == i64::MAX,
    }
}

pub open spec fn retirement_home_fields_result<Stored>(
    primary: Option<(&Stored, bool)>,
    superseded: Option<&Stored>,
    fields: &RetirementHomeFields<'_, Stored>,
) -> bool {
    &&& fields.superseded == superseded
    &&& match fields.primary {
        Some(selected) => primary matches Some((stored, null)) && stored == selected && !null,
        None => !(primary matches Some((_, null)) && !null),
    }
}

pub open spec fn retirement_home_plan_result<Attachment>(
    native_cleanup_present: Option<bool>,
    attachment: Option<(Attachment, bool)>,
    plan: &RetirementHomePlan<Attachment>,
) -> bool {
    let missing = native_cleanup_present matches Some(recorded) && !recorded;
    let native_attachment = attachment matches Some((_, native)) && native;
    &&& plan.home_released
    &&& plan.native_cleaned == (native_cleanup_present is Some)
    &&& match &plan.cleanup {
        RetirementHomeCleanup::Keep => !missing,
        RetirementHomeCleanup::RecordReservation => missing && !native_attachment,
        RetirementHomeCleanup::RecordAttachment(exact) =>
            missing && (attachment matches Some((observed, native)) && native && observed == *exact),
    }
}


#[verifier::prophetic]
pub open spec fn retirement_home_cleanup_answers<
    'a, R, C, A, K, E, F: FnOnce(A) -> Result<K, E>,
>(
    native: &Option<RetirementNativeHome<'a, R, C>>,
    released: bool, receipt: &Option<(A, bool)>, build: F,
) -> bool {
    match (native, released, receipt) {
        (Some(original), false, Some((attachment, true))) if !original.cleanup_present => {
            &&& build.requires((*attachment,))
            &&& forall|one: Result<K, E>, other: Result<K, E>|
                #[trigger] build.ensures((*attachment,), one)
                && #[trigger] build.ensures((*attachment,), other) ==> one == other
        }
        _ => native.is_none() || released || native->Some_0.cleanup_present
            || !(receipt matches Some((_, native_authority)) && *native_authority),
    }
}

#[verifier::prophetic]
pub open spec fn retirement_home_write_result<
    'a, R, C, A, K, E, F: FnOnce(A) -> Result<K, E>,
>(
    native: &Option<RetirementNativeHome<'a, R, C>>,
    released: bool, receipt: &Option<(A, bool)>, build: F,
    output: &Result<RetirementHomeWrite<'a, R, C, K>, E>,
) -> bool {
    match native {
        None => output matches Ok(write) && write.released && write.native is None,
        Some(original) if original.cleanup_present =>
            output matches Ok(write) && write.released
                && (write.native matches Some(native_write)
                    && native_write.cleaned && native_write.cleanup is Keep),
        Some(original) => match (released, receipt) {
            (false, Some((attachment, true))) => match output {
                Err(error) => build.ensures((*attachment,), Err(*error)),
                Ok(write) => write.released && (write.native matches Some(native_write)
                    && native_write.cleaned
                    && (native_write.cleanup matches RetirementCleanupWrite::Attachment(cleanup)
                        && build.ensures((*attachment,), Ok(cleanup)))),
            },
            _ => output matches Ok(write) && write.released
                && (write.native matches Some(native_write)
                    && native_write.cleaned
                    && (native_write.cleanup matches RetirementCleanupWrite::Reservation { request, claim }
                        && request == original.request && claim == original.claim)),
        },
    }
}

#[verifier::prophetic]
pub open spec fn retirement_home_commit_answers<
    H, E, V: Fn(&H) -> Result<(), E>, A: FnOnce(H) -> Result<H, E>,
>(
    home: &H, validate: V, apply: A,
) -> bool {
    &&& validate.requires((home,))
    &&& forall|one: Result<(), E>, other: Result<(), E>|
        #[trigger] validate.ensures((home,), one) && #[trigger] validate.ensures((home,), other)
            ==> one == other
    &&& (validate.ensures((home,), Ok(())) ==> {
        &&& apply.requires((*home,))
        &&& forall|one: Result<H, E>, other: Result<H, E>|
            #[trigger] apply.ensures((*home,), one) && #[trigger] apply.ensures((*home,), other)
                ==> one == other
        &&& forall|next: H| #[trigger] apply.ensures((*home,), Ok(next)) ==> {
            &&& validate.requires((&next,))
            &&& forall|one: Result<(), E>, other: Result<(), E>|
                #[trigger] validate.ensures((&next,), one) && #[trigger] validate.ensures((&next,), other)
                    ==> one == other
        }
    })
}

#[verifier::prophetic]
pub open spec fn retirement_home_commit_result<
    H, E, V: Fn(&H) -> Result<(), E>, A: FnOnce(H) -> Result<H, E>,
>(
    home: &H, validate: V, apply: A, output: &Result<H, E>,
) -> bool {
    match output {
        Ok(next) => validate.ensures((home,), Ok(()))
            && apply.ensures((*home,), Ok(*next))
            && validate.ensures((next,), Ok(())),
        Err(error) => validate.ensures((home,), Err(*error))
            || (validate.ensures((home,), Ok(()))
                && (apply.ensures((*home,), Err(*error))
                    || exists|next: H| #[trigger] apply.ensures((*home,), Ok(next))
                        && validate.ensures((&next,), Err(*error)))),
    }
}

}

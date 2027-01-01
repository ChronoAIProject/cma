use vstd::string::StringSliceAdditionalSpecFns;

verus! {

#[verifier::prophetic]
pub open spec fn update_end_follows_rule<H, F: FnOnce(&H, &H) -> bool>(
    receipt: Seq<u8>, current: &EndRow<'_, H>, next: &EndRow<'_, H>, same_home: F, follows: bool,
) -> bool {
    follows <==> lower_hex_rule(receipt, true) && next.id@ == current.id@ && next.owner@ == current.owner@
        && same_home.ensures((next.home, current.home), true)
        && next.revision == current.revision + 1
}

pub open spec fn update_end_rule<R>(rollback: Option<R>, status: SandboxStatus, end: Option<UpdateEnd<R>>) -> bool {
    end == match rollback {
        None => if status is Active { Some(UpdateEnd::Target) } else { None },
        Some(authority) => if status is Active {
            Some(UpdateEnd::Original(authority))
        } else if status is Paused {
            Some(UpdateEnd::Paused(authority))
        } else {
            None
        },
    }
}

#[verifier::prophetic]
pub open spec fn used_dispatch_rule<D, F: FnOnce(&D, &D) -> bool>(
    stored: Option<D>, used: Option<&D>, same: F, dispatch: Option<D>,
) -> bool {
    match (stored, used) {
        (Some(stored), Some(used)) => match dispatch {
            Some(dispatch) => dispatch == stored && same.ensures((&stored, used), true),
            None => same.ensures((&stored, used), false),
        },
        _ => dispatch is None,
    }
}

pub open spec fn active_runtime_rule(
    runtime: Option<EndedRuntime<'_>>, image: &str, generation: u64, receiver: &UsedReceiver<'_>, admitted: bool,
) -> bool {
    admitted <==> match runtime {
        Some(runtime) => runtime.image@ == image@ && runtime.id@ == receiver.runtime_id@
            && runtime.generation == Some(generation) && receiver.generation == generation
            && (runtime.boot matches Some(boot) && boot@ == receiver.boot_id@),
        None => false,
    }
}

pub open spec fn paused_runtime_rule<D, R>(
    dispatch: Option<D>, runtime: Option<R>, retained: Option<RetainedImage<'_>>, original: &RetainedImage<'_>, admitted: bool,
) -> bool {
    admitted <==> dispatch is None && runtime is None
        && (retained matches Some(retained) && retained.id@ == original.id@ && retained.image@ == original.image@)
}

pub open spec fn end_generation_rule<F>(high_water: u64, generation: u64, followup: Option<F>, settled: bool) -> bool {
    settled <==> high_water == generation && followup is None
}

pub open spec fn request_fails_rule<T>(target: &str, request: Option<EndedRequest<'_, T>>, fails: bool) -> bool {
    fails <==> (request matches Some(request) && request.target@ == target@
        && request.started is Some && request.completed is None && request.failed is None)
}

pub open spec fn update_failure_rule(cause: RollbackCause, failure: UpdateFailure) -> bool {
    failure is TimedOut <==> cause is Deadline
}

pub open spec fn first_failure_rule<F>(recorded: Option<F>, named: F, failure: F) -> bool {
    failure == match recorded {
        Some(recorded) => recorded,
        None => named,
    }
}

/// The order of two texts: the first different byte decides, and a text that only goes on comes later.
pub open spec fn text_precedes(left: Seq<u8>, right: Seq<u8>) -> bool {
    exists|at: int| 0 <= at < right.len() && at <= left.len()
        && (forall|i: int| 0 <= i < at ==> #[trigger] left[i] == right[i])
        && (at == left.len() || left[at] < #[trigger] right[at])
}

pub open spec fn later_time_rule(observed: &str, stored: &str, later: &str) -> bool {
    later@ == if text_precedes(observed.spec_bytes(), stored.spec_bytes()) { stored@ } else { observed@ }
}

pub open spec fn reported_image_rule(
    from: SandboxStatus, to: SandboxStatus, running: Option<&str>, rolled_back: bool,
    image: Result<Option<&str>, UnnamedImage>,
) -> bool {
    let reports = !rolled_back && from is Rotating && to is Active;
    let named = running matches Some(running) && running@.len() > 0;
    &&& image is Err <==> reports && !named
    &&& image matches Ok(Some(image)) ==> reports && (running matches Some(running) && image@ == running@)
    &&& image matches Ok(None) ==> !reports
}

pub open spec fn ended_phase_rule(rolled_back: bool, phase: OpExecPhase) -> bool {
    phase is FencingRollback <==> rolled_back
}

pub open spec fn resumed_pause_rule<D, P>(dispatch: Option<D>, pause: Option<P>, resumed: Option<(D, P)>) -> bool {
    resumed == match (dispatch, pause) {
        (Some(dispatch), Some(pause)) => Some((dispatch, pause)),
        _ => None,
    }
}

}

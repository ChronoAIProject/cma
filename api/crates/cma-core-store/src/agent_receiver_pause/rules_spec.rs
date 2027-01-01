// The exact conditions under which a stored operation stopped or replaced a runtime.

verus! {

pub open spec fn full(digest: Seq<u8>) -> bool {
    digest.len() == 64 && forall|i: int| 0 <= i < 64 ==> crate::agent_log_segments::startup_failure::projection::rules::hexadecimal(#[trigger] digest[i])
}

pub open spec fn full_text(digest: Option<&[u8]>) -> bool {
    digest matches Some(text) && full(text@)
}

pub open spec fn names(stored: Option<&str>, text: &str) -> bool {
    stored matches Some(found) && found@ == text@
}

pub open spec fn receiver_pause_digest_rule(digest: Option<&[u8]>, valid: bool) -> bool {
    valid <==> full_text(digest)
}

pub open spec fn receiver_pause_replacement_rule(lease: &LeaseObservation<'_>, end: &StoredEnd<'_>, replacement: Option<Replacement>) -> bool {
    let ended = {
        &&& lease.phase is Executing
        &&& names(end.phase, "executing")
        &&& end.fence == Some(lease.fence)
        &&& full_text(end.digest)
    };
    match replacement {
        Some(Replacement::Revive) => ended && lease.kind is ReviveSandbox,
        Some(Replacement::ImageUpdate) => ended && lease.kind is UpdateSandboxImage,
        None => !(ended && (lease.kind is ReviveSandbox || lease.kind is UpdateSandboxImage)),
    }
}

pub open spec fn receiver_pause_successor_rule(original: &BoundRuntime<'_>, successor: &BoundRuntime<'_>, high_water: u64, replaced: bool) -> bool {
    replaced <==> {
        &&& successor.runtime@ == original.runtime@
        &&& original.generation matches Some(before) && before > 0 && (successor.generation matches Some(after) && after > before && after == high_water)
        &&& original.boot matches Some(before) && before@.len() > 0 && (successor.boot matches Some(after) && after@.len() > 0 && after@ != before@)
    }
}

pub open spec fn receiver_pause_revive_rule(lease: &LeaseObservation<'_>, stored: &StoredRevive<'_>, successor: &BoundRuntime<'_>, recorded: bool) -> bool {
    recorded <==> {
        &&& names(stored.operation, lease.id)
        &&& stored.fence == Some(lease.fence)
        &&& successor.version@ == stored.version@
        &&& names(stored.runtime, successor.runtime)
        &&& successor.boot matches Some(boot) && names(stored.boot, boot)
        &&& full_text(stored.receipt)
        &&& full_text(stored.payload)
    }
}

pub open spec fn receiver_pause_update_rule(lease: &LeaseObservation<'_>, target: &UpdateTarget<'_>, result: &UpdateResult<'_>, successor: &BoundRuntime<'_>, recorded: bool) -> bool {
    recorded <==> {
        &&& target.operation@ == lease.id@
        &&& target.origin == lease.origin
        &&& successor.generation == Some(target.generation)
        &&& target.image@ == successor.version@
        &&& names(result.operation, lease.id)
        &&& names(result.request, target.request)
        &&& result.origin == Some(target.origin)
        &&& result.fence == Some(lease.fence)
        &&& result.generation == Some(target.generation)
        &&& names(result.runtime, successor.runtime)
        &&& successor.boot matches Some(boot) && names(result.boot, boot)
        &&& names(result.actual, successor.version)
        &&& names(result.target, target.image)
        &&& names(result.original, target.original)
        &&& result.rollback == Some(false)
        &&& full_text(result.receipt)
    }
}

pub open spec fn receiver_pause_active_rule(status: SandboxStatus, holder: Option<ReplacementHolder>) -> bool {
    holder == match status {
        SandboxStatus::Active => Some(ReplacementHolder::Current),
        SandboxStatus::Retiring => Some(ReplacementHolder::Sealed),
        _ => None,
    }
}

pub open spec fn receiver_pause_paused_rule(status: SandboxStatus, kind: MajorOpKind, holder: Option<PauseHolder>) -> bool {
    holder == match status {
        SandboxStatus::Paused => if kind is ReviveSandbox { Some(PauseHolder::FailedRevive) } else { Some(PauseHolder::Current) },
        SandboxStatus::Retiring => Some(PauseHolder::Sealed),
        _ => None,
    }
}

pub open spec fn sealed_first(ended: &SealedOperation<'_>, operation: &str, fence: u64) -> bool {
    &&& ended.retire_operation@ == operation@
    &&& ended.retire_fence == fence
    &&& ended.operation@ != operation@
    &&& ended.fence < fence
}

pub open spec fn receiver_pause_seal_rule(ended: &SealedOperation<'_>, operation: &str, fence: u64, sealed: bool) -> bool {
    sealed <==> sealed_first(ended, operation, fence)
}

pub open spec fn receiver_pause_end_rule(pause: &SealedOperation<'_>, kept: &PauseEnd<'_>, stored: &PauseEnd<'_>, operation: &str, fence: u64, sealed: bool) -> bool {
    sealed <==> {
        &&& sealed_first(pause, operation, fence)
        &&& pause.operation@.len() > 0
        &&& kept.fence == stored.fence
        &&& kept.digest@ == stored.digest@
        &&& kept.receipt@ == stored.receipt@
    }
}

pub open spec fn receiver_pause_failure_rule(lease: &LeaseObservation<'_>, status: SandboxStatus, running: bool, end: &StoredEnd<'_>, cause: Option<&str>, failure: Option<(u64, &str)>) -> bool {
    let ended = {
        &&& status is Paused
        &&& !running
        &&& lease.kind is ReviveSandbox
        &&& lease.phase is FencingRollback
        &&& names(end.phase, "fencing_rollback")
        &&& end.fence == Some(lease.fence)
        &&& full_text(end.digest)
    };
    match failure {
        Some((fence, code)) => {
            &&& ended
            &&& fence == lease.fence
            &&& if names(cause, "deadline") { code@ == "sandbox_revive_timeout"@ } else { names(cause, "effect_refused") && code@ == "runtime_unavailable"@ }
        },
        None => !(ended && (names(cause, "deadline") || names(cause, "effect_refused"))),
    }
}

pub open spec fn receiver_pause_rollback_rule(suspended: &BoundRuntime<'_>, runtime: &str, image: Option<&str>, home: u64, high_water: u64, stopped: Option<u64>) -> bool {
    let kept = {
        &&& suspended.generation == Some(home)
        &&& 0 < home <= high_water
        &&& suspended.runtime@ == runtime@
        &&& names(image, suspended.version)
    };
    stopped == if kept { Some(home) } else { None }
}

pub open spec fn receiver_pause_stored_rule(end: &StoredEnd<'_>, running: bool, suspended: &ReceiptBinding<'_>, runtime: &str, boot: &str, receipt: Option<&[u8]>, paused: bool) -> bool {
    paused <==> {
        &&& names(end.phase, "executing")
        &&& !running
        &&& suspended.binding.runtime@ == runtime@
        &&& names(suspended.binding.boot, boot)
        &&& receipt matches Some(stored) && (suspended.receipt matches Some(computed) && stored@ == computed@)
        &&& end.fence is Some
        &&& full_text(end.digest)
    }
}

pub open spec fn receiver_pause_lease_rule(lease: &LeaseObservation<'_>, operation: &str, fence: u64, held: bool) -> bool {
    held <==> {
        &&& lease.kind is PauseSandbox
        &&& lease.phase is Executing
        &&& lease.fence == fence
        &&& lease.id@.len() > 0
        &&& operation@ == lease.id@
    }
}

pub open spec fn receiver_pause_generation_rule(binding: &BoundRuntime<'_>, runtime: &str, stopped: Option<u64>) -> bool {
    stopped == if binding.runtime@ == runtime@ && binding.generation != Some(0u64) { binding.generation } else { None }
}

pub open spec fn receiver_pause_start_rule(binding: &BoundRuntime<'_>, started: Option<(u64, &str)>) -> bool {
    match started {
        Some((generation, boot)) => {
            &&& generation > 0 && binding.generation == Some(generation)
            &&& boot@.len() > 0 && names(binding.boot, boot)
        },
        None => !{
            &&& binding.generation matches Some(generation) && generation > 0
            &&& binding.boot matches Some(boot) && boot@.len() > 0
        },
    }
}

pub open spec fn paused_binding(generation: u64, boot: &str, receipt: &[u8], bound: &ReceiptBinding<'_>) -> bool {
    &&& bound.binding.generation == Some(generation)
    &&& names(bound.binding.boot, boot)
    &&& bound.receipt matches Some(computed) && computed@ == receipt@
}

pub open spec fn receiver_pause_binding_rule(generation: u64, boot: &str, receipt: &[u8], bound: &ReceiptBinding<'_>, named: bool) -> bool {
    named <==> paused_binding(generation, boot, receipt, bound)
}

pub open spec fn receiver_pause_ended_rule(
    lease: &LeaseObservation<'_>, operation: &str, fence: u64, generation: u64, boot: &str, receipt: &[u8],
    bound: &ReceiptBinding<'_>, ended: bool,
) -> bool {
    ended <==> {
        &&& receiver_pause_lease_rule(lease, operation, fence, true)
        &&& receiver_pause_binding_rule(generation, boot, receipt, bound, true)
    }
}

pub open spec fn receiver_pause_stopped_rule(generation: u64, boot: &str, receipt: &[u8], suspended: &ReceiptBinding<'_>, kept: Option<&ReceiptBinding<'_>>, stopped: Option<StoppedBinding>) -> bool {
    let restarted = {
        &&& suspended.binding.generation matches Some(current) && current > generation
        &&& kept matches Some(kept) && kept.binding.runtime@ == suspended.binding.runtime@ && paused_binding(generation, boot, receipt, kept)
    };
    stopped == if paused_binding(generation, boot, receipt, suspended) {
        Some(StoppedBinding::Suspended)
    } else if restarted {
        Some(StoppedBinding::Kept)
    } else {
        None
    }
}

pub open spec fn receiver_pause_order_rule(pause: &str, end: &PauseEnd<'_>, revive: &str, fence: u64, earlier: bool) -> bool {
    earlier <==> {
        &&& pause@.len() > 0 && revive@.len() > 0
        &&& pause@ != revive@
        &&& 0 < end.fence < fence
        &&& full(end.digest@)
        &&& full(end.receipt@)
    }
}

pub open spec fn receiver_pause_predecessor_rule(end: &PauseEnd<'_>, pause: &PausedHome<'_>, sandbox: &str, home: Option<&str>, stopped: Option<StoppedBinding>, same: bool) -> bool {
    same <==> {
        &&& full(end.digest@)
        &&& pause.sandbox@ == sandbox@
        &&& names(home, pause.home)
        &&& stopped is Some
    }
}

pub open spec fn receiver_pause_before_rule(
    end: &PauseEnd<'_>, pause: &PausedHome<'_>, sandbox: &str, home: Option<&str>, stopped: Option<StoppedBinding>,
    lease: &LeaseObservation<'_>, operation: &str, before: bool,
) -> bool {
    before <==> {
        &&& receiver_pause_predecessor_rule(end, pause, sandbox, home, stopped, true)
        &&& receiver_pause_lease_rule(lease, operation, end.fence, true)
    }
}

pub open spec fn covering(stopped: Option<u64>, captured: u64) -> bool {
    stopped matches Some(stopped) && 0 < captured <= stopped
}

pub open spec fn receiver_pause_cover_rule(stopped: Option<u64>, captured: u64, covered: Option<u64>) -> bool {
    covered == if covering(stopped, captured) { stopped } else { None }
}

pub open spec fn reaches(binding: Option<BoundRuntime<'_>>, runtime: &str, captured: u64) -> bool {
    binding matches Some(bound) && bound.runtime@ == runtime@ && covering(bound.generation, captured)
}

pub open spec fn receiver_pause_reach_rule(binding: Option<BoundRuntime<'_>>, runtime: &str, captured: u64, covers: bool) -> bool {
    covers <==> reaches(binding, runtime, captured)
}

pub open spec fn receiver_pause_retired_rule(parent: &RetiredParent<'_>, homes: &[Option<&str>], runtime: &str, captured: u64, ended: bool) -> bool {
    let known = {
        ||| reaches(parent.runtime, runtime, captured)
        ||| reaches(parent.suspended, runtime, captured)
        ||| exists|i: int| 0 <= i < homes@.len() && crate::agent_control_lineage::rules::lineage_text_rule(#[trigger] homes@[i], runtime, true)
    };
    let unnamed = {
        &&& parent.status is Retired
        &&& parent.runtime is None && parent.suspended is None
        &&& forall|i: int| 0 <= i < homes@.len() ==> (#[trigger] homes@[i]) is None
    };
    ended <==> {
        &&& parent.sealed
        &&& parent.status is Retiring || parent.status is Retired
        &&& 0 < captured <= parent.high_water
        &&& known || unnamed
    }
}

}

use cma_sandbox_domain::lease::lease_facts;

verus! {

pub open spec fn inspection_park_text(value: Option<&str>, expected: Seq<char>) -> bool {
    value matches Some(text) && text@ == expected
}

pub open spec fn inspection_park_flag(stored: ParkFlag) -> bool {
    stored matches ParkFlag::Value(value) && value
}

pub open spec fn inspection_park_whole(stored: ParkNumber, least: int) -> bool {
    stored matches ParkNumber::Int64(value) && value >= least
}

pub open spec fn inspection_park_filter_rule(enabled: bool, matching: bool, result: ParkFilter) -> bool {
    &&& (result is Unfiltered <==> !enabled)
    &&& (result is Parked <==> enabled && matching)
}

pub open spec fn inspection_park_readable_rule(version: ParkNumber, id_is_uuid: bool, runtime: Seq<u8>, result: bool) -> bool {
    result <==> (version == ParkNumber::Int32(1) || version == ParkNumber::Int64(1)) && id_is_uuid && runtime.len() > 0
}

pub open spec fn inspection_park_kind_rule(operation: ParkText, step: ParkText, result: bool) -> bool {
    result <==> !(operation is Absent && step is Absent)
}

pub open spec fn inspection_park_flags_rule(stored: &StoredParkFlags, result: Option<ParkFlags>) -> bool {
    let unreadable = stored.inspection_confirmed is Other || stored.retry is Other || stored.retry_claimed is Other
        || stored.probe_spent is Other || stored.probe_at is Other;
    match result {
        None => unreadable,
        Some(flags) => {
            &&& !unreadable && flags.probe_pending == (stored.probe_at is At)
            &&& flags.inspection_confirmed == inspection_park_flag(stored.inspection_confirmed)
            &&& flags.retry == inspection_park_flag(stored.retry)
            &&& flags.retry_claimed == inspection_park_flag(stored.retry_claimed)
            &&& flags.probe_spent == inspection_park_flag(stored.probe_spent)
        },
    }
}

pub open spec fn inspection_park_named(conversation: Option<&[u8]>) -> bool {
    conversation matches Some(text) && text@.len() > 0
}

pub open spec fn inspection_park_settled_fence(envelope: ParkEnvelope) -> Option<int> {
    match envelope {
        ParkEnvelope::Absent => Some(0int),
        ParkEnvelope::Document { fields, fence } => match fence {
            ParkNumber::Int64(value) if fields == 1 && value > 0 => Some(value as int),
            ParkNumber::Int32(value) if fields == 1 && value > 0 => Some(value as int),
            _ => None,
        },
        ParkEnvelope::Other => None,
    }
}

pub open spec fn inspection_park_connection_rule(
    conversation: Option<&[u8]>, generation: ParkNumber, envelope: ParkEnvelope, result: Option<i64>,
) -> bool {
    let settled = inspection_park_settled_fence(envelope);
    match result {
        Some(fence) => inspection_park_named(conversation) && !(generation is Absent) && settled == Some(fence as int),
        None => !inspection_park_named(conversation) || generation is Absent || settled is None,
    }
}

pub open spec fn inspection_park_retained_rule(marker: &RetainedMarker, flags: &ParkFlags, result: bool) -> bool {
    result <==> {
        &&& marker.fence is Absent && marker.originating_fence is Absent
        &&& inspection_park_whole(marker.generation, 1) && inspection_park_whole(marker.revision, 0)
        &&& inspection_park_whole(marker.epoch, 1) && inspection_park_whole(marker.settled_fence, 0)
        &&& inspection_park_named(marker.conversation)
        &&& match marker.conversation_generation {
            ParkNumber::Int32(value) => value >= 0,
            ParkNumber::Int64(value) => value >= 0,
            _ => false,
        }
        &&& flags.inspection_confirmed ==> flags.retry_claimed && flags.probe_spent
    }
}

pub open spec fn inspection_park_step_rule(step: &str, result: bool) -> bool {
    result <==> {
        ||| step@ == "install_skill"@ ||| step@ == "wait_for_workspace"@ ||| step@ == "add_worktree"@
        ||| step@ == "materialize_home"@ ||| step@ == "open_conversation"@ ||| step@ == "publish_ready"@
        ||| step@ == "publish_connection"@ ||| step@ == "dispatch_first_message"@ ||| step@ == "fence_interaction"@
        ||| step@ == "close_process"@ ||| step@ == "publish_stopped"@ ||| step@ == "ensure_process_closed"@
        ||| step@ == "remove_home"@ ||| step@ == "remove_worktree"@ ||| step@ == "publish_deleted"@
        ||| step@ == "restart_conversation"@ ||| step@ == "restart_teardown"@ ||| step@ == "none"@
    }
}

// A numbered park derives its identity from the operation. A work-step park carries no numbered field.
pub open spec fn inspection_park_replaced_rule(marker: &ReplacedMarker, result: bool) -> bool {
    result <==> !marker.connection_present
        && (marker.id matches ParkText::Text(id) && marker.fence matches ParkNumber::Int64(fence) && match marker.operation {
            ParkText::Text(_) => {
                &&& marker.step is Absent && marker.generation is Int64
                &&& marker.originating_fence matches ParkNumber::Int64(origin) && 1 <= origin <= fence
                &&& inspection_park_text(marker.derived_id, id@)
            },
            ParkText::Absent => {
                &&& marker.step matches ParkText::Text(step) && inspection_park_step_rule(step, true)
                &&& fence > 0 && marker.id_is_uuid && marker.ready_at is Text
                &&& marker.attempts matches ParkNumber::Int64(attempts) && 0 <= attempts <= u32::MAX
                &&& marker.originating_fence is Absent && marker.generation is Absent
            },
            ParkText::Other => false,
        })
}

pub open spec fn inspection_park_generation_rule(previous: ParkNumber, result: Option<i64>) -> bool {
    match result {
        Some(next) => (previous is Absent && next == 1)
            || (previous matches ParkNumber::Int64(value) && value > 0 && next == value + 1),
        None => !(previous is Absent)
            && (previous matches ParkNumber::Int64(value) ==> value <= 0 || value == i64::MAX),
    }
}

pub open spec fn inspection_park_key_rule(operation: Seq<u8>, fence: u64, generation: i64, result: bool) -> bool {
    result <==> operation.len() > 0 && fence > 0 && generation > 0
}

pub open spec fn inspection_park_retained_key_rule(
    conversation: Option<&[u8]>, runtime: ParkNumber, generation: i64, result: bool,
) -> bool {
    result <==> inspection_park_named(conversation) && generation > 0 && match runtime {
        ParkNumber::Int64(value) => value >= 0,
        ParkNumber::Int32(value) => value >= 0,
        _ => false,
    }
}

pub open spec fn inspection_park_holds(prior: Option<&PriorRetained>) -> bool {
    prior matches Some(prior) && prior.same_connection && prior.same_binding
}

pub open spec fn inspection_park_recovery_rule(prior: Option<&PriorRetained>, result: RecoveryPlan) -> bool {
    if !inspection_park_holds(prior) {
        result is Proceed
    } else {
        let flags = prior->Some_0.flags;
        &&& !(result is Proceed) && (result is Retire <==> flags.inspection_confirmed)
        &&& (result is ConsumeRetry <==> !flags.inspection_confirmed && flags.retry)
        &&& (result is ConsumeProbe <==> !flags.inspection_confirmed && !flags.retry && flags.probe_pending)
    }
}

pub open spec fn inspection_park_refusal_rule(
    prior: Option<&PriorRetained>, same_report: bool, reason: &str, result: RefusalPlan,
) -> bool {
    let active = inspection_park_holds(prior) && !prior->Some_0.flags.inspection_confirmed;
    let flags = prior->Some_0.flags;
    let temporary = reason@ == "deadline"@ || reason@ == "local_capacity_refused"@ || reason@ == "transport_unavailable"@;
    match result {
        RefusalPlan::Replay => active && same_report && !flags.retry_claimed && !flags.retry,
        RefusalPlan::Park { probe_spent, probe } => {
            &&& !(active && same_report && !flags.retry_claimed && !flags.retry)
            &&& probe_spent == (active && (flags.probe_pending || flags.probe_spent))
            &&& probe == (temporary && !probe_spent)
        },
    }
}

pub open spec fn inspection_park_numbered_refusal_rule(prior: Option<&PriorNumbered>, reason: &str, result: RefusalPlan) -> bool {
    let flags = prior->Some_0.flags;
    let repeated = prior is Some && prior->Some_0.same_report && !flags.retry_claimed;
    match result {
        RefusalPlan::Replay => repeated,
        RefusalPlan::Park { probe_spent, probe } => {
            &&& !repeated
            &&& probe_spent == (prior is Some && prior->Some_0.same_effect && (flags.probe_pending || flags.probe_spent))
            &&& probe == (!probe_spent && (reason@ == "deadline"@ || reason@ == "transport_unavailable"@))
        },
    }
}

pub open spec fn inspection_park_claim_read_rule(
    enabled: bool, marker: bool, envelope: bool, operation: ParkText, result: bool,
) -> bool {
    result <==> enabled && marker && envelope && operation is Text
}

pub open spec fn inspection_park_origin(lease: &ActiveOpLease) -> u64 {
    match lease_facts(lease).3 { Some(fence) => fence, None => lease_facts(lease).2 }
}

pub open spec fn inspection_park_number(stored: Option<i64>, expected: u64) -> bool {
    stored matches Some(value) && value == expected
}

pub open spec fn inspection_park_claimed_rule(
    marker: &ClaimMarker, incumbent: &ActiveOpLease, successor: &ActiveOpLease, result: bool,
) -> bool {
    let (held, next) = (lease_facts(incumbent), lease_facts(successor));
    let origin = inspection_park_origin(incumbent);
    result <==> {
        &&& marker.version == Some(1i64) && marker.inspection_confirmed != Some(true) && marker.id_present
        &&& marker.same_binding && inspection_park_text(marker.operation, held.0)
        &&& inspection_park_number(marker.fence, held.2) && inspection_park_number(marker.originating_fence, origin)
        &&& next.0 == held.0 && next.1 == held.1 && next.6 == held.6 && next.2 >= held.2
        &&& inspection_park_origin(successor) == origin
    }
}

pub open spec fn inspection_park_claim_rule(
    marker: &ClaimMarker, incumbent: &ActiveOpLease, successor: &ActiveOpLease, result: ClaimPlan,
) -> bool {
    let (held, next) = (lease_facts(incumbent), lease_facts(successor));
    let continued = inspection_park_claimed_rule(marker, incumbent, successor, true);
    let cleanup = held.1 is StopAgent || held.1 is DeleteAgent;
    match result {
        ClaimPlan::Proceed => !continued || (next.2 == held.2 && !cleanup),
        ClaimPlan::Hold => continued && if next.2 == held.2 { cleanup } else {
            marker.retry != Some(true) && marker.probe_at_ms is None
        },
        ClaimPlan::Retry => continued && next.2 > held.2 && marker.retry == Some(true),
        ClaimPlan::Probe { at_ms } => continued && next.2 > held.2 && marker.retry != Some(true)
            && marker.probe_at_ms == Some(at_ms),
    }
}

pub open spec fn inspection_park_owner_rule(
    claimed: &str, owner_agent: &str, instance: &str, lease: &ActiveOpLease, result: bool,
) -> bool {
    let held = lease_facts(lease);
    result <==> owner_agent@ == claimed@ && held.4 == instance@ && held.0 != ""@ && held.2 != 0
}

pub open spec fn inspection_park_hold_query_rule(result: HoldQuery) -> bool {
    &&& result.version == 1 && result.lease_fields == 1 && result.no_fence == 0
    &&& result.text_type@ == "string"@ && result.document_type@ == "object"@ && result.fence_type@ == "long"@
    &&& result.lease_fence_types@.len() == 2 && result.lease_fence_types[0]@ == "int"@
        && result.lease_fence_types[1]@ == "long"@
    &&& result.absent_lease_types@.len() == 2 && result.absent_lease_types[0]@ == "missing"@
        && result.absent_lease_types[1]@ == "null"@
    &&& result.released_by@.len() == 2 && result.released_by[0]@ == "retry"@
        && result.released_by[1]@ == "inspection_confirmed"@
    &&& result.probe_type@ == "date"@ && result.server_time@ == "$$NOW"@
}

pub open spec fn inspection_park_probe_rule(at_ms: i64, now_ms: Option<i64>, result: bool) -> bool {
    result <==> (now_ms matches Some(now) && at_ms <= now)
}

pub open spec fn inspection_confirm_owner_rule(
    claimed: &str, owner: Option<&ConfirmOwner>, lease: &ActiveOpLease, result: bool,
) -> bool {
    let held = lease_facts(lease);
    let origin = inspection_park_origin(lease);
    result <==> {
        &&& owner is Some && owner->Some_0.agent@ == claimed@ && owner->Some_0.instance@ == held.4
        &&& held.0 != ""@ && 0 < origin <= held.2
    }
}

pub open spec fn inspection_confirm_query_rule(lease: &ActiveOpLease, result: ConfirmQuery) -> bool {
    let held = lease_facts(lease);
    &&& result.before_deadline == !(held.1 is StopAgent || held.1 is DeleteAgent)
    &&& result.origin_stored == (inspection_park_origin(lease) != held.2)
}

pub open spec fn inspection_confirm_proof_rule(proof: StoredProof, marker: bool, result: ConfirmPlan) -> bool {
    &&& (result is Settled <==> proof is Null)
    &&& (result is Confirm <==> proof == StoredProof::Document { id: true, binding: true } && marker)
}

pub open spec fn inspection_confirm_marker_rule(marker: &ConfirmMarker, lease: &ActiveOpLease, result: ConfirmPlan) -> bool {
    let held = lease_facts(lease);
    let named = marker.same_runtime && marker.same_binding && marker.retry_claimed == Some(true)
        && inspection_park_text(marker.id, marker.proof_id@) && inspection_park_text(marker.operation, held.0)
        && inspection_park_number(marker.fence, held.2)
        && inspection_park_number(marker.originating_fence, inspection_park_origin(lease));
    &&& (result is Conflict <==> !named)
    &&& (result is Settled <==> named && marker.inspection_confirmed == Some(true))
}

}

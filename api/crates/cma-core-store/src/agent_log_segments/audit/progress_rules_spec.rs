use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn agent_log_audit_integer_fields_rule(record: [&str; 6], checkpoint: [&str; 3]) -> bool {
    &&& record@[0]@ == "format_version"@ && record@[1]@ == "expires_at_ms"@ && record@[2]@ == "fence"@
    &&& record@[3]@ == "step"@ && record@[4]@ == "through_seq"@ && record@[5]@ == "head_revision"@
    &&& checkpoint@[0]@ == "next_ordinal"@ && checkpoint@[1]@ == "checked_entries"@
    &&& checkpoint@[2]@ == "checked_bytes"@
}

pub open spec fn agent_log_audit_status_rule(stored: &str, status: Option<AuditStatus>) -> bool {
    status == if stored@ == "running"@ {
        Some(AuditStatus::Running)
    } else if stored@ == "complete"@ {
        Some(AuditStatus::Complete)
    } else if stored@ == "installed"@ {
        Some(AuditStatus::Installed)
    } else if stored@ == "cancelled"@ {
        Some(AuditStatus::Cancelled)
    } else if stored@ == "corrupt"@ {
        Some(AuditStatus::Corrupt)
    } else {
        None
    }
}

pub open spec fn agent_log_audit_request_rule(agent: &str, audit: &str, admitted: bool) -> bool {
    admitted == (1 <= agent.spec_bytes().len() <= 512 && 1 <= audit.spec_bytes().len() <= 128)
}

pub open spec fn agent_log_audit_claim_rule(stored: StoredClaim, cancel: bool, now: i64, step: ClaimStep) -> bool {
    let running = stored.status is Running;
    let held = !cancel && stored.expires > now;
    let room = stored.fence < i64::MAX && now + 30_000 <= i64::MAX;
    &&& (step is Settled) == !running
    &&& (step is Held) == (running && held)
    &&& (step is Write) == (running && !held && room)
    &&& step matches ClaimStep::Write(claim) ==> {
        &&& claim.fence == stored.fence + 1
        &&& claim.expires == if cancel { 0 } else { now + 30_000 }
        &&& claim.keep_stage == (!cancel && !stored.collecting)
        &&& claim.expired_by == if cancel { None } else { Some(now) }
    }
}

pub open spec fn agent_log_audit_lease_rule(keep: bool, step: i64, now: i64, lease: Option<WriteLease>) -> bool {
    &&& (lease is Some) == (step < i64::MAX && (keep ==> now + 30_000 <= i64::MAX))
    &&& lease matches Some(lease) ==> lease.step == step + 1
        && lease.expires == if keep { now + 30_000 } else { 0 }
}

pub open spec fn audit_checkpoint_within(checkpoint: StoredCheckpoint, captured: &CapturedLog<'_>) -> bool {
    &&& 0 <= checkpoint.next_ordinal <= captured.ordinal + 1
    &&& 0 <= checkpoint.entries <= captured.last
    &&& 0 <= checkpoint.bytes <= captured.lifetime
    &&& checkpoint.semantic == checkpoint.entries
}

pub open spec fn audit_generation_bounded(generation: &str) -> bool {
    1 <= generation.spec_bytes().len() <= 160
}

pub open spec fn audit_identity_current(
    stored: ProgressIdentity<'_>, expected: ProgressIdentity<'_>, captured: CapturedLog<'_>,
) -> bool {
    &&& stored.id@ == expected.id@
    &&& stored.agent@ == expected.agent@ && captured.agent@ == expected.agent@
    &&& captured.head_agent@ == expected.agent@
    &&& stored.audit@ == expected.audit@
    &&& stored.incarnation@ == expected.incarnation@ && captured.incarnation@ == expected.incarnation@
}

pub open spec fn agent_log_audit_progress_rule(
    stored: StoredProgress<'_>, expected: ProgressIdentity<'_>, captured: CapturedLog<'_>,
    checkpoint: StoredCheckpoint, admitted: bool,
) -> bool {
    admitted == {
        &&& stored.format == 2
        &&& audit_identity_current(stored.identity, expected, captured)
        &&& stored.through == captured.last && captured.agent_last == captured.last
        &&& stored.revision == captured.revision
        &&& stored.fence >= 0 && stored.step >= 0
        &&& audit_generation_bounded(stored.generation) && stored.generation@ != captured.generation@
        &&& audit_checkpoint_within(checkpoint, &captured)
        &&& stored.status is Some && (stored.staged ==> stored.status == Some(AuditStatus::Running))
    }
}

pub open spec fn agent_log_audit_stage_rule(generation: &str, result: &str, live: &str, private: bool) -> bool {
    private == (audit_generation_bounded(generation) && generation@ != result@ && generation@ != live@)
}

pub open spec fn agent_log_audit_stage_phase_rule(phase: Option<&str>, stored: bool) -> bool {
    stored == (phase matches Some(phase) && phase@ == "promoting"@)
}

pub open spec fn agent_log_audit_stage_admission_rule(
    generation: &str, result: &str, promoting: Option<PromotingUnit<'_>>, checkpoint: StoredCheckpoint,
    captured: CapturedLog<'_>, limits: (i64, i64), admitted: bool,
) -> bool {
    let private = audit_generation_bounded(generation) && generation@ != result@
        && generation@ != captured.generation@;
    match promoting {
        Some(unit) => if private {
            agent_log_audit_promotion_rule(unit, checkpoint, captured, limits, admitted)
        } else {
            !admitted
        },
        None => admitted == private,
    }
}

pub open spec fn agent_log_audit_promotion_rule(
    unit: PromotingUnit<'_>, checkpoint: StoredCheckpoint, captured: CapturedLog<'_>, limits: (i64, i64),
    admitted: bool,
) -> bool {
    checkpoint.entries >= 0 && checkpoint.bytes >= 0 && checkpoint.next_ordinal < i64::MAX
        && captured.ordinal < i64::MAX ==> admitted == {
        &&& unit.completed.next_ordinal == checkpoint.next_ordinal + 1
        &&& 0 <= unit.completed.entries - checkpoint.entries <= limits.0
        &&& unit.completed.entries <= captured.last
        &&& 0 <= unit.completed.bytes - checkpoint.bytes <= limits.1
        &&& unit.completed.bytes <= captured.lifetime
        &&& unit.completed.semantic == unit.completed.entries
        &&& unit.tail == (unit.completed.next_ordinal == captured.ordinal + 1)
        &&& unit.cursor matches Some(cursor) ==> 1 <= cursor.spec_bytes().len() <= 2048
    }
}

}

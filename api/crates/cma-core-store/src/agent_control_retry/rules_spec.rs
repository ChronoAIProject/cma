verus! {

pub open spec fn retry_control_rule(status: AgentStatus, kind: MajorOpKind, result: bool) -> bool {
    result == match status {
        AgentStatus::Stopping => kind is StopAgent,
        AgentStatus::Deleting => kind is DeleteAgent,
        _ => false,
    }
}

pub open spec fn retry_lease_rule(lease: LeaseObservation<'_>, result: bool) -> bool {
    result == {
        &&& lease.phase is Executing
        &&& lease.id@ != ""@
        &&& 0 < lease.origin <= lease.fence
    }
}

pub open spec fn retry_holder_rule(owner: Option<RetryOwner<'_>>, agent: &str, member: &str, result: bool) -> bool {
    result == (owner matches Some(held) && held.agent@ == agent@ && held.member@ == member@ && held.epoch > 0)
}

pub open spec fn class_byte(byte: u8) -> bool {
    97 <= byte <= 122 || 48 <= byte <= 57 || byte == 95
}

pub open spec fn retry_class_rule(class: Seq<u8>, result: bool) -> bool {
    result == (1 <= class.len() <= 96 && forall |i: int| 0 <= i < class.len() ==> class_byte(#[trigger] class[i]))
}

pub open spec fn retry_allowed_rule(
    status: AgentStatus, lease: &LeaseObservation<'_>, owner: Option<RetryOwner<'_>>, agent: &str, class: Seq<u8>, result: bool,
) -> bool {
    result <==> {
        &&& retry_control_rule(status, lease.kind, true)
        &&& retry_lease_rule(*lease, true)
        &&& retry_holder_rule(owner, agent, lease.owner, true)
        &&& retry_class_rule(class, true)
    }
}

pub open spec fn same_kind(left: MajorOpKind, right: MajorOpKind) -> bool {
    left == right && (left is StopAgent || left is DeleteAgent)
}

pub open spec fn retry_same_control_rule(prior: Option<LeaseObservation<'_>>, current: LeaseObservation<'_>, result: bool) -> bool {
    result == (prior matches Some(held) && {
        &&& held.id@ == current.id@
        &&& same_kind(held.kind, current.kind)
        &&& held.origin == current.origin
        &&& held.fence <= current.fence
    })
}

pub open spec fn retry_wait_rule(base_ns: u128, attempts: u32, wait: u128) -> bool {
    let base = if base_ns < 1_000_000_000 { 1_000_000_000int } else { base_ns as int };
    let factor = if attempts == 0 { 1int } else if attempts == 1 { 2 } else if attempts == 2 { 4 } else if attempts == 3 { 8 } else { 16 };
    let longest = if base > 300_000_000_000 { base } else { 300_000_000_000int };
    wait == if base * factor < longest { base * factor } else { longest }
}

pub open spec fn retry_start_rule(now_ms: u64, updated_seconds: u64, result: bool) -> bool {
    result == (updated_seconds * 1000 <= now_ms)
}

pub open spec fn retry_repeated_rule(tail: Option<FailedControl<'_>>, failed: FailedControl<'_>, result: bool) -> bool {
    result == (tail matches Some(last) && {
        &&& last.agent@ == failed.agent@
        &&& last.sequence == failed.sequence
        &&& same_kind(last.kind, failed.kind)
        &&& last.operation@ == failed.operation@
        &&& last.origin == failed.origin
        &&& last.class@ == failed.class@
    })
}

pub open spec fn retry_detail_rule(class: &str, ledger: FailureText<'_>, startup: FailureText<'_>, refused: &str, detail: &str) -> bool {
    detail@ == if class@ == ledger.class@ { ledger.detail@ } else if class@ == startup.class@ { startup.detail@ } else { refused@ }
}

pub open spec fn retry_marker_rule(exhausted: Option<&str>, marker: &str, result: bool) -> bool {
    result == (exhausted matches Some(class) && class@ == marker@)
}

pub open spec fn retry_segment_rule(marker: bool, active: (i64, i64), pending: (i64, i64), capacity: AppendCapacity) -> bool {
    let room = crate::agent_log_segments::writer_plan::capacity::publication_segment_fits(AppendCapacity::Normal, active, pending, true);
    match capacity {
        AppendCapacity::Normal => !marker && room,
        AppendCapacity::StopOrFailure => marker || !room,
        AppendCapacity::Delete => false,
    }
}

#[verifier::prophetic]
pub open spec fn retry_audited_rule<E, F: FnOnce() -> LegacyAudit<E>>(marker: bool, audit: F, result: Result<AppendCapacity, E>) -> bool {
    match result {
        Ok(AppendCapacity::Normal) => !marker && audit.ensures((), LegacyAudit::<E>::Fits),
        Ok(AppendCapacity::StopOrFailure) => marker || audit.ensures((), LegacyAudit::<E>::Full),
        Ok(AppendCapacity::Delete) => false,
        Err(error) => !marker && audit.ensures((), LegacyAudit::<E>::Failed(error)),
    }
}

pub open spec fn retry_hint_rule(marker: bool, sequence: u64, revision: u64, pending: usize, proof: Option<LegacyProof>, result: bool) -> bool {
    let (entries, bytes) = crate::agent_log_segments::writer_plan::capacity::publication_ceiling(AppendCapacity::Normal);
    result == {
        ||| marker
        ||| sequence >= entries
        ||| proof matches Some(kept) && kept.sequence == sequence && kept.revision == revision && kept.bytes + pending > bytes
    }
}

pub open spec fn retry_marker_step_rule(capacity: AppendCapacity, marker: bool, entries: usize, step: MarkerStep) -> bool {
    match step {
        MarkerStep::Drop => capacity is StopOrFailure && marker,
        MarkerStep::Replace => capacity is StopOrFailure && !marker && entries > 0,
        MarkerStep::Keep => !(capacity is StopOrFailure) || (!marker && entries == 0),
    }
}

pub open spec fn retry_history_rule(entries: usize, marker: bool, retries: bool, logs: bool, recent: bool, result: bool) -> bool {
    result == ((entries == 0 || marker) && retries && logs && recent)
}

// The kept history may be asked for, so the stored retry is read.
pub open spec fn retry_history_asked(entries: usize, marker: bool, retries: bool, logs: bool, recent: bool) -> bool {
    retry_history_rule(entries, marker, retries, logs, recent, true)
}

#[verifier::prophetic]
pub open spec fn retry_history_use_rule<E, F: FnOnce() -> Result<bool, E>>(
    entries: usize, marker: bool, retries: bool, logs: bool, recent: bool, stored: F, result: Result<bool, E>,
) -> bool {
    if retry_history_rule(entries, marker, retries, logs, recent, true) {
        stored.ensures((), result)
    } else {
        result matches Ok(used) && !used
    }
}

pub open spec fn retry_stored_rule(stored: StoredRetry<'_>, operation: &str, origin: u64, sequence: i64, result: bool) -> bool {
    result == {
        &&& stored.operation matches Some(named) && named@ == operation@
        &&& match stored.origin { Some(begun) => begun == origin, None => origin > i64::MAX }
        &&& stored.sequence == Some(sequence)
    }
}

pub open spec fn retry_digest_rule(stored: Option<Fingerprint<'_>>, expected: &Fingerprint<'_>, result: bool) -> bool {
    result == (stored matches Some(kept) && crate::agent_log_storage::rollout_slots::rules::slot_fingerprint_rule(&kept, expected, true))
}

pub open spec fn retry_history_proved_rule(
    tail: Option<Fingerprint<'_>>, last: &Fingerprint<'_>, raw: Option<Fingerprint<'_>>, head: &Fingerprint<'_>,
    proved: u64, sequence: u64, result: bool,
) -> bool {
    result == {
        &&& retry_digest_rule(tail, last, true)
        &&& retry_digest_rule(raw, head, true)
        &&& proved == sequence
    }
}

pub open spec fn published_end_rule<T>(written: Option<T>, observed: Option<T>, end: Option<T>) -> bool {
    end == if written is Some { written } else { observed }
}

pub open spec fn pending_length(lengths: Seq<usize>) -> nat
    decreases lengths.len(),
{
    if lengths.len() == 0 {
        0
    } else {
        pending_length(lengths.take(lengths.len() - 1)) + lengths[lengths.len() - 1] as nat
    }
}

pub open spec fn retry_pending_bytes_rule(lengths: Seq<usize>, total: usize) -> bool {
    let exact = pending_length(lengths);
    total as nat == if exact <= usize::MAX { exact } else { usize::MAX as nat }
}

} // verus!

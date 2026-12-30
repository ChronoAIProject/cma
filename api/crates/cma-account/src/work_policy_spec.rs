verus! {

pub open spec fn shifted_receipt_time_rule(observed: Option<u64>, duration: u64, result: Option<u64>) -> bool {
    match result {
        Some(seconds) => observed.is_some() && seconds as int == observed->Some_0 as int + duration as int,
        None => observed.is_none() || observed->Some_0 as int + duration as int > u64::MAX,
    }
}

pub open spec fn claim_input_rule(holder_present: bool, positive_lease: bool, due: bool, result: bool) -> bool {
    !result <==> !holder_present || !positive_lease || !due
}

pub open spec fn next_claim_fence_rule(current: u64, result: Option<u64>) -> bool {
    &&& (result.is_none() <==> current == u64::MAX)
    &&& (result.is_some() ==> result->Some_0 as int == current as int + 1)
}

pub open spec fn release_lease_rule(before: ErasureWork, release: LeaseRelease, after: ErasureWork) -> bool {
    &&& after.next_fence == before.next_fence
    &&& after.lease.is_none()
    &&& (match release {
        LeaseRelease::Reset { at } => after.ready_at == at && after.attempts == 0,
        LeaseRelease::Defer { until } => after.ready_at == until && after.attempts == before.attempts,
        LeaseRelease::Retry { until, attempts } => after.ready_at == until && after.attempts == attempts,
        LeaseRelease::KeepSchedule => after.ready_at == before.ready_at && after.attempts == before.attempts,
    })
}

pub open spec fn renew_lease_rule(before: ErasureWork, expiry: String, after: ErasureWork, result: bool) -> bool {
    &&& (result <==> before.lease.is_some())
    &&& (after.lease.is_some() <==> result)
    &&& after.ready_at == before.ready_at && after.next_fence == before.next_fence
    &&& after.attempts == before.attempts
    &&& (result ==> after.lease->Some_0.expires_at == expiry
        && after.lease->Some_0.fence == before.lease->Some_0.fence
        && after.lease->Some_0.token == before.lease->Some_0.token
        && after.lease->Some_0.holder == before.lease->Some_0.holder)
}

pub open spec fn install_lease_rule(before: ErasureWork, lease: ErasureLease, successor: u64, after: ErasureWork) -> bool {
    &&& after.lease == Some(lease)
    &&& after.next_fence == successor
    &&& after.ready_at == before.ready_at
    &&& after.attempts == before.attempts
}

pub open spec fn first_work_rule(at: &str, work: ErasureWork) -> bool {
    &&& work.ready_at@ == at@
    &&& work.attempts == 0
    &&& work.next_fence == 1
    &&& work.lease.is_none()
}

pub open spec fn request_deadline_rule(requested: Option<u64>, result: Option<u64>) -> bool {
    &&& (result.is_none() <==> requested.is_none() || requested->Some_0 as int + 604_800 > u64::MAX)
    &&& (result.is_some() ==> result->Some_0 as int - requested->Some_0 as int == 604_800)
}

pub open spec fn completed_history_rule<P>(before: Seq<P>, completed: P, after: Seq<P>) -> bool {
    &&& after.len() == before.len() + 1
    &&& after.take(before.len() as int) =~= before
    &&& after.last() == completed
}


pub open spec fn erasure_fence_admission_rule(fence_live: bool, time_valid: bool, result: ErasureFenceAdmission) -> bool {
    &&& (result == ErasureFenceAdmission::Stale <==> !fence_live)
    &&& (result == ErasureFenceAdmission::InvalidTime <==> fence_live && !time_valid)
    &&& (result == ErasureFenceAdmission::Live <==> fence_live && time_valid)
}

pub open spec fn erasure_active_status_rule(status: AccountDeletionStatus, result: bool) -> bool {
    result <==> status == AccountDeletionStatus::Running || status == AccountDeletionStatus::Blocked
}

pub open spec fn erasure_rearm_admission_rule(status: AccountDeletionStatus, result: bool) -> bool {
    result <==> status == AccountDeletionStatus::Blocked
}

pub open spec fn erasure_status_write_rule<B>(
    write: ErasureStatusWrite<B>,
    status: AccountDeletionStatus,
    block: Option<B>,
) -> bool {
    match write {
        ErasureStatusWrite::Block(reason) => status == AccountDeletionStatus::Blocked && block == Some(reason),
        ErasureStatusWrite::Rearm => status == AccountDeletionStatus::Running && block.is_none(),
    }
}

pub open spec fn erasure_position_rule(step: ErasureStep, position: usize) -> bool {
    &&& position < ERASURE_ORDER@.len()
    &&& ERASURE_ORDER@[position as int] == step
}

pub open spec fn new_receipt_identity_rule(subject_present: bool, receipt_id_valid: bool, allowed: bool) -> bool {
    !allowed <==> !subject_present || !receipt_id_valid
}

pub open spec fn initial_erasure_state_rule(requested_at: &str, initial: InitialErasureState) -> bool {
    &&& initial.status == AccountDeletionStatus::Running
    &&& initial.step == ErasureStep::Inventory
    &&& first_work_rule(requested_at, initial.work)
    &&& initial.revision == 1 && initial.event_seq == 1
}


pub open spec fn completion_deadlines_rule(observed: u64, retention: u64, result: Option<CompletionDeadlines>) -> bool {
    &&& (result.is_none() <==> observed as int + retention as int > u64::MAX
        || observed as int + 86_400 > u64::MAX)
    &&& (result.is_some() ==> result->Some_0.expires_at as int - observed as int == retention as int
        && result->Some_0.reverify_at as int - observed as int == 86_400)
}

pub open spec fn claim_reservation_rule(
    fence: u64, revision: u64, sequence: u64, expiry_is_later: bool, result: Option<ErasureClaim>,
) -> bool {
    &&& (result.is_none() <==> !expiry_is_later || fence == u64::MAX || revision == u64::MAX || sequence == u64::MAX)
    &&& (result.is_some() ==> {
        let claim = result->Some_0;
        &&& claim.fence == fence
        &&& claim.next_fence as int == fence as int + 1
        &&& claim.revision as int == revision as int + 1
        &&& claim.sequence as int == sequence as int + 1
    })
}

pub open spec fn silent_erasure_change_rule(
    before: ErasureWork, after: ErasureWork,
    revision: u64, new_revision: u64, sequence: u64, new_sequence: u64,
    change: SilentErasureChange, result: bool,
) -> bool {
    &&& (result <==> revision < u64::MAX && match change {
        SilentErasureChange::Renew { expiry_is_later, .. } => before.lease.is_some() && expiry_is_later,
        SilentErasureChange::Defer { .. } => true,
    })
    &&& new_sequence == sequence
    &&& (if result {
        &&& new_revision as int == revision as int + 1
        &&& match change {
            SilentErasureChange::Renew { expires_at, .. } => renew_lease_rule(before, expires_at, after, true),
            SilentErasureChange::Defer { until } => release_lease_rule(before, LeaseRelease::Defer { until }, after),
        }
    } else {
        new_revision == revision && after == before
    })
}

pub open spec fn erasure_advance_frame<C>(
    step: (ErasureStep, ErasureStep), work: (ErasureWork, ErasureWork),
    counters: ((u64, u64), (u64, u64)),
    history: (Seq<StepProgress<C>>, Seq<StepProgress<C>>),
    at: &str, counts: C, audit_counts: C, event: Option<WorkAudit<C>>,
) -> bool {
    &&& (event.is_none() <==> step.0 == ErasureStep::VerifyNoResidue || !audit_counter_available(counters.0))
    &&& (match event {
        None => step.0 == step.1 && work.0 == work.1 && counters.0 == counters.1 && history.0 == history.1,
        Some(audit) => {
            let progress = history.1.last();
            &&& history.1.len() == history.0.len() + 1
            &&& history.1.take(history.0.len() as int) =~= history.0
            &&& successors_in_erasure_order(step.0, step.1)
            &&& next_audit_revision(counters, audit.sequence)
            &&& audit.step == step.0
            &&& audit.kind == (ErasureEventKind::Completed { counts: audit_counts })
            &&& progress.step == step.0
            &&& progress.completed_at@ == at@
            &&& progress.counts == counts
            &&& work.1.next_fence == work.0.next_fence
            &&& work.1.lease.is_none()
            &&& work.1.attempts == 0
            &&& work.1.ready_at@ == at@
        },
    })
}

pub open spec fn successors_in_erasure_order(before: ErasureStep, after: ErasureStep) -> bool {
    match before {
        ErasureStep::Inventory => after == ErasureStep::RetireSandboxes,
        ErasureStep::RetireSandboxes => after == ErasureStep::ReleaseHomes,
        ErasureStep::ReleaseHomes => after == ErasureStep::EraseRecords,
        ErasureStep::EraseRecords => after == ErasureStep::EraseObjects,
        ErasureStep::EraseObjects => after == ErasureStep::RevokeCredentials,
        ErasureStep::RevokeCredentials => after == ErasureStep::VerifyNoResidue,
        ErasureStep::VerifyNoResidue => false,
    }
}

pub open spec fn audit_counter_available(counters: (u64, u64)) -> bool {
    counters.0 < u64::MAX && counters.1 < u64::MAX
}

pub open spec fn next_audit_revision(counters: ((u64, u64), (u64, u64)), audit_sequence: u64) -> bool {
    &&& counters.1.0 as int == counters.0.0 as int + 1
    &&& counters.1.1 as int == counters.0.1 as int + 1
    &&& audit_sequence == counters.1.1
}

pub open spec fn erasure_retry_frame<C>(
    prior: ErasureWork, after: ErasureWork, counters: ((u64, u64), (u64, u64)),
    step: ErasureStep, ready_at: String, failure: ErasureFailureCode, event: Option<WorkAudit<C>>,
) -> bool {
    &&& (event.is_none() <==> prior.attempts == u32::MAX || !audit_counter_available(counters.0))
    &&& (match event {
        None => after == prior && counters.0 == counters.1,
        Some(audit) => {
            &&& next_audit_revision(counters, audit.sequence)
            &&& audit.step == step
            &&& audit.kind == (ErasureEventKind::Retried { failure })
            &&& after.lease.is_none()
            &&& after.ready_at == ready_at
            &&& after.attempts as int == prior.attempts as int + 1
            &&& after.next_fence == prior.next_fence
        },
    })
}

pub open spec fn erasure_status_frame<C>(
    status: (AccountDeletionStatus, AccountDeletionStatus), block: (Option<ErasureBlock>, Option<ErasureBlock>),
    work: (ErasureWork, ErasureWork), counters: ((u64, u64), (u64, u64)),
    step: ErasureStep, change: ErasureStatusChange, event: Option<WorkAudit<C>>,
) -> bool {
    &&& (event.is_none() <==> !audit_counter_available(counters.0)
        || change is Rearm && status.0 != AccountDeletionStatus::Blocked)
    &&& (match event {
        None => status.0 == status.1 && block.0 == block.1 && work.0 == work.1 && counters.0 == counters.1,
        Some(audit) => {
            &&& next_audit_revision(counters, audit.sequence)
            &&& audit.step == step
            &&& match change {
                ErasureStatusChange::Block { reason, audit_reason } => {
                    &&& status.1 == AccountDeletionStatus::Blocked
                    &&& block.1 == Some(reason)
                    &&& release_lease_rule(work.0, LeaseRelease::KeepSchedule, work.1)
                    &&& audit.kind == (ErasureEventKind::Blocked { reason: audit_reason })
                },
                ErasureStatusChange::Rearm { at } => {
                    &&& status.1 == AccountDeletionStatus::Running
                    &&& block.1.is_none()
                    &&& release_lease_rule(work.0, LeaseRelease::Reset { at }, work.1)
                    &&& audit.kind == ErasureEventKind::Rearmed
                },
            }
        },
    })
}


pub open spec fn request_identity_frame<I, S>(
    id: I, subject: S, digest: String, result: ErasureRequestIdentity<I, S>,
) -> bool {
    &&& result.id == id
    &&& result.subject == Some(subject)
    &&& result.subject_hash == digest
    &&& result.active_subject_hash.is_some() && result.active_subject_hash->Some_0@ == digest@
}

pub open spec fn erasure_started_audit_frame<C>(
    step: ErasureStep, sequence: u64, result: WorkAudit<C>,
) -> bool {
    &&& result.step == step
    &&& result.sequence == sequence
    &&& result.kind == ErasureEventKind::Started
}

}

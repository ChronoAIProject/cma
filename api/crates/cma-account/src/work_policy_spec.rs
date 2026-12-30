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

}

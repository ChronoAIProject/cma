use crate::store::runtime_activity::order::strict_byte_order;
use cma_types::resource_access::has_non_whitespace;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn sandbox_work_reset_rule(
    ready_at: &String, attempts: u32, lease: &Option<SandboxWorkLease>, requested: String,
) -> bool {
    ready_at@ == requested@ && attempts == 0 && lease is None
}

pub open spec fn sandbox_work_settlement_rule(
    recovery: &Option<RetirementCredentialRecovery>, ready_at: &String, attempts: u32,
    lease: &Option<SandboxWorkLease>, requested: String,
) -> bool {
    recovery is None && sandbox_work_reset_rule(ready_at, attempts, lease, requested)
}

pub open spec fn sandbox_work_due_rule(ready_at: &str, lease: &Option<SandboxWorkLease>, now: &str, due: bool) -> bool {
    due == (ready_at@ != RETIREMENT_STOPPED@
        && !strict_byte_order(now.spec_bytes(), ready_at.spec_bytes())
        && match lease {
            Some(current) => !strict_byte_order(now.spec_bytes(), encode_utf8(current.expires_at@)),
            None => true,
        })
}

pub open spec fn sandbox_work_owner_rule(lease: &Option<SandboxWorkLease>, holder: &str, fence: u64, owns: bool) -> bool {
    owns == match lease {
        None => false,
        Some(current) => current.holder@ == holder@ && current.fence == fence,
    }
}

pub open spec fn sandbox_work_claim_rule(
    ready_at: &str, previous: &Option<SandboxWorkLease>, before: u64, holder: String, now: &str,
    expires_at: String, retained: &Option<SandboxWorkLease>, next: u64, result: Result<u64, SandboxModelError>,
) -> bool {
    let valid = has_non_whitespace(holder@)
        && strict_byte_order(now.spec_bytes(), encode_utf8(expires_at@))
        && sandbox_work_due_rule(ready_at, previous, now, true);
    if !valid {
        &&& result == Err(SandboxModelError::InvalidValue { field: "sandbox.work.lease" })
        &&& retained == previous && next == before
    } else if before == u64::MAX {
        &&& result == Err(SandboxModelError::InvalidValue { field: "sandbox.work.next_fence" })
        &&& retained == previous && next == before
    } else {
        &&& result == Ok(before)
        &&& next as int == before as int + 1
        &&& retained is Some
        &&& retained->0.holder@ == holder@
        &&& retained->0.fence == before
        &&& retained->0.expires_at@ == expires_at@
    }
}

pub open spec fn sandbox_work_retry_rule(
    previous: &Option<SandboxWorkLease>, before: u32, ready_at: &String, holder: &str, fence: u64, next_ready_at: String,
    retained: &Option<SandboxWorkLease>, next: u32, new_ready_at: &String, result: Result<(), SandboxModelError>,
) -> bool {
    if !sandbox_work_owner_rule(previous, holder, fence, true) {
        &&& result == Err(SandboxModelError::InvalidValue { field: "sandbox.work.fence" })
        &&& retained == previous && next == before && new_ready_at@ == ready_at@
    } else if before == u32::MAX {
        &&& result == Err(SandboxModelError::InvalidValue { field: "sandbox.work.attempts" })
        &&& retained == previous && next == before && new_ready_at@ == ready_at@
    } else {
        &&& result == Ok(())
        &&& retained is None
        &&& next as int == before as int + 1
        &&& new_ready_at@ == next_ready_at@
    }
}

} // verus!

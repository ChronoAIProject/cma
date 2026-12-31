use crate::lease::lease_facts;

verus! {

pub open spec fn sandbox_operation_owns_work(
    status: SandboxStatus, kind: MajorOpKind, result: bool,
) -> bool {
    result == (
        (status is Provisioning && (kind is ClaimPreparedSandbox || kind is ProvisionSandbox))
        || (status is Pausing && kind is PauseSandbox)
        || (status is Reviving && kind is ReviveSandbox)
        || (status is Rotating && kind is UpdateSandboxImage)
        || (status is Retiring && kind is RetireSandbox)
    )
}

pub open spec fn retained_operation_rule(
    status: SandboxStatus, lease: Option<&ActiveOpLease>, result: Option<&ActiveOpLease>,
) -> bool {
    match lease {
        Some(lease) if sandbox_operation_owns_work(status, lease_facts(lease).1, true) =>
            result == Some(lease),
        _ => result is None,
    }
}

pub open spec fn hydrate_operation_rule(
    previous: Option<&ActiveOpLease>, replacement: Option<ActiveOpLease>,
    failure: Option<(u64, &'static str)>,
    result: (Option<ActiveOpLease>, Option<(u64, &'static str)>),
) -> bool {
    let unchanged = match (previous, replacement) {
        (Some(old), Some(new)) => lease_facts(old) == lease_facts(&new),
        (None, None) => true,
        _ => false,
    };
    result.0 == replacement && result.1 == if unchanged { failure } else { None }
}

pub open spec fn lifecycle_claim_rule(
    status: SandboxStatus, lease: Option<&ActiveOpLease>, result: Option<&ActiveOpLease>,
) -> bool {
    let active = status is Pausing || status is Reviving || status is Rotating;
    if active && lease is Some && sandbox_operation_owns_work(status, lease_facts(lease->Some_0).1, true)
        && lease_facts(lease->Some_0).7 is Executing {
        result == lease
    } else {
        result is None
    }
}

pub open spec fn lifecycle_authority_rule(
    status: SandboxStatus, lease: Option<&ActiveOpLease>, holder: &str, fence: u64, result: bool,
) -> bool {
    result <==> {
        &&& lease is Some
        &&& lifecycle_claim_rule(status, lease, lease)
        &&& lease_facts(lease->Some_0).4 == holder@
        &&& lease_facts(lease->Some_0).2 == fence
    }
}

pub open spec fn numbered_control(c: char) -> bool {
    (c as u32) <= 31 || 127 <= (c as u32) <= 159
}

pub open spec fn numbered_lease_header_rule(lease: &ActiveOpLease, result: bool) -> bool {
    let fields = lease_facts(lease);
    result <==> {
        &&& vstd::utf8::encode_utf8(fields.0).len() <= 256
        &&& exists |i: int| 0 <= i < fields.0.len() && !(#[trigger] fields.0[i]).is_whitespace()
        &&& forall |i: int| 0 <= i < fields.0.len() ==> !numbered_control(#[trigger] fields.0[i])
        &&& exists |i: int| 0 <= i < fields.4.len() && !(#[trigger] fields.4[i]).is_whitespace()
        &&& 1 <= (if fields.3 is Some { fields.3->Some_0 } else { fields.2 }) <= fields.2
        &&& fields.5 > 0 && fields.6 > 0
    }
}

pub open spec fn numbered_home_ready_rule<Attachment, Recovery>(
    status: SandboxStatus, attachment: Option<&Attachment>, recovery: Option<&Recovery>, result: bool,
) -> bool {
    result <==> attachment is Some && ((status is Pausing || status is Reviving) ==> recovery is Some)
}

pub open spec fn lifecycle_runtime_binding_rule(binding: &RuntimeBinding, at: &str, result: bool) -> bool {
    let id = binding.runtime_id@;
    let version = binding.runtime_version@;
    result <==> {
        &&& crate::runtime_binding::runtime_boot_id_shape_rule(binding, true)
        &&& 0 < vstd::utf8::encode_utf8(id).len() <= 512
        &&& 0 < vstd::utf8::encode_utf8(version).len() <= 512
        &&& !id[0].is_whitespace() && !id.last().is_whitespace()
        &&& !version[0].is_whitespace() && !version.last().is_whitespace()
        &&& forall |i: int| 0 <= i < id.len() ==> !numbered_control(#[trigger] id[i])
        &&& forall |i: int| 0 <= i < version.len() ==> !numbered_control(#[trigger] version[i])
        &&& binding.bound_at@ == at@
        &&& !cma_types::clock::utc_text_result(at, None)
    }
}

pub open spec fn lifecycle_retry_rule(
    status: SandboxStatus, lease: Option<&ActiveOpLease>, holder: &str, fence: u64,
    ready: Seq<char>, updated: Seq<char>, attempts: u32, revision: u64, result: Option<LifecycleRetry>,
) -> bool {
    let admitted = lifecycle_authority_rule(status, lease, holder, fence, true)
        && !cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(ready), None)
        && !cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(updated), None)
        && attempts < u32::MAX && revision < u64::MAX;
    if admitted {
        &&& result is Some
        &&& result->Some_0.ready_at@ == ready
        &&& result->Some_0.updated_at@ == updated
        &&& result->Some_0.attempts as int == attempts as int + 1
        &&& result->Some_0.revision as int == revision as int + 1
        &&& result->Some_0.worker is None
    } else {
        result is None
    }
}

pub closed spec fn lifecycle_start_fields(start: LifecycleClaimStart) -> (ActiveOpLease, u64, u64, Seq<char>, Seq<char>) {
    (*start.lease, start.revision, start.next_revision, start.ready_at@, start.updated_at@)
}

pub open spec fn lifecycle_claim_start_rule(
    status: SandboxStatus, lease: Option<&ActiveOpLease>, holder: &str, fence: u64,
    revision: u64, ready: Seq<char>, updated: Seq<char>, result: Option<LifecycleClaimStart>,
) -> bool {
    if lifecycle_authority_rule(status, lease, holder, fence, true)
        && !cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(ready), None)
        && !cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(updated), None)
        && revision != u64::MAX {
        &&& result is Some
        &&& lifecycle_start_fields(result->Some_0) == (*lease->Some_0, revision, (revision + 1) as u64, ready, updated)
    } else {
        result is None
    }
}

pub open spec fn lifecycle_claim_finish_rule(
    start: LifecycleClaimStart, status: SandboxStatus, lease: Option<&ActiveOpLease>,
    revision: u64, result: Option<LifecycleClaimUpdate>,
) -> bool {
    let original = lifecycle_start_fields(start);
    if lease is Some && lease_facts(&original.0) == lease_facts(lease->Some_0)
        && (revision == original.1 || revision == original.2) {
        &&& result is Some
        &&& result->Some_0.revision == original.2
        &&& result->Some_0.updated_at@ == original.4
        &&& match result->Some_0.schedule {
            LifecycleSchedule::Reset(ready) => ready@ == original.3
                && sandbox_operation_owns_work(status, lease_facts(lease->Some_0).1, true),
            LifecycleSchedule::Settle(ready) => ready@ == original.3
                && sandbox_operation_owns_work(status, lease_facts(lease->Some_0).1, false),
        }
    } else {
        result is None
    }
}

pub open spec fn lifecycle_cancel_rule<Failed, Unpublished, Recovery, Provision>(
    failed: Option<Failed>, unpublished: Option<Unpublished>, attempted: bool,
    recovery: Option<Recovery>, provision: Option<Provision>, notice: Option<String>,
) -> bool {
    &&& failed is None
    &&& unpublished is None
    &&& !attempted
    &&& recovery is None
    &&& provision is None
    &&& notice is None
}

}

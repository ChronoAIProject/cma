verus! {

use crate::writer::lexically_before;
use cma_sandbox_domain::lease::{lease_facts, lease_renew_rule};
use vstd::utf8::encode_utf8;

pub open spec fn ordinary_renewal_live_result(
    claimed: OrdinaryCustody<'_>, current: OrdinaryCustody<'_>, now: &str, result: bool,
) -> bool {
    result <==> (claimed.holder@, claimed.fence) == (current.holder@, current.fence)
        && lexically_before(encode_utf8(now@), encode_utf8(current.expiry@))
}

pub open spec fn memory_workspace_renewal_result(
    kind: Option<MajorOpKind>, incumbent: Option<&ActiveOpLease>, holder: &str,
    now_ms: i64, result: MemoryWorkspaceRenewal,
) -> bool {
    let legacy = kind is None && incumbent is None;
    let lease = incumbent->Some_0;
    let matching = incumbent is Some && kind == Some(lease_facts(lease).1)
        && lease_facts(lease).4 == holder@;
    match result {
        MemoryWorkspaceRenewal::Ordinary => legacy,
        MemoryWorkspaceRenewal::Paired(replacement) =>
            matching && lease_renew_rule(lease, now_ms, Some(replacement)),
        MemoryWorkspaceRenewal::Refused =>
            !legacy && (!matching || lease_renew_rule(lease, now_ms, None)),
    }
}

pub open spec fn workspace_renewal_ms_result(seconds: Option<u64>, result: Option<i64>) -> bool {
    let millis = seconds->Some_0 as int * 1_000;
    &&& (result is Some <==> seconds is Some && millis <= i64::MAX as int)
    &&& (result is Some ==> result->Some_0 as int == millis)
}

}

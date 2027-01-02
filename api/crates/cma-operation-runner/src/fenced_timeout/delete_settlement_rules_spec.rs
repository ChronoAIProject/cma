verus! {
use cma_sandbox_domain::lease::{
    lease_facts, lease_reacquire_rule, lease_renew_rule, lease_takeover_rule,
};

pub open spec fn agent_delete_lease_write_rule(
    store: DeleteClaimStore, incumbent: &ActiveOpLease, member: Seq<char>,
    now_ms: i64, duration_ms: i64, write: DeleteLeaseWrite<'_>,
) -> bool {
    let fields = lease_facts(incumbent);
    let origin = match fields.3 { Some(origin) => origin, None => fields.2 };
    let unclaimed = fields.4 == "unclaimed"@;
    let first = !(store is Mongo) || (fields.5 == 0 && origin == fields.2 && fields.7 is Executing);
    let expiry = now_ms as int + duration_ms as int;
    let assignable = first && i64::MIN <= expiry <= i64::MAX;
    if unclaimed {
        if assignable {
            write matches DeleteLeaseWrite::Assign { retained, member: chosen, expires_ms }
                && *retained == *incumbent && chosen@ == member && expires_ms as int == expiry
        } else {
            write is Invalid
        }
    } else if now_ms < fields.5 && (!(store is Mongo) || fields.4 != member) {
        write is Hold
    } else {
        let replacement = if write matches DeleteLeaseWrite::Replace(lease) { Some(lease) } else { None };
        &&& (write is Replace || write is Hold)
        &&& if now_ms < fields.5 {
            lease_renew_rule(incumbent, now_ms, replacement)
        } else if fields.4 == member {
            lease_reacquire_rule(incumbent, now_ms, replacement)
        } else {
            lease_takeover_rule(incumbent, member, now_ms, replacement)
        }
    }
}

pub open spec fn agent_delete_memory_receipt_rule(
    receipt: DeleteMemoryReceipt<'_>, fence: u64, slot: &str, operation: &str, allowed: bool,
) -> bool {
    allowed == (receipt.authority_fence == fence && receipt.slot@ == slot@
        && receipt.operation@ == operation@ && receipt.active_turn is None)
}

pub open spec fn agent_delete_memory_witness_rule(current: AgentStatus, next: AgentStatus, record: bool) -> bool {
    record == (current is Deleting && next is Deleted)
}

} // verus!

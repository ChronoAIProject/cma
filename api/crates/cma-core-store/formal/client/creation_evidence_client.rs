use cma_core_store::creation_evidence::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_creation_sandbox_id(accepted: &str, empty_suffix: &str)
    requires
        accepted.spec_bytes() == seq![115u8, 98u8, 120u8, 95u8, 97u8],
        empty_suffix.spec_bytes() == seq![115u8, 98u8, 120u8, 95u8],
{
    let valid = valid_sandbox_id(accepted);
    let empty = valid_sandbox_id(empty_suffix);
    assert(valid && !empty); // checks creation_sandbox_id with creation_evidence_client::check_creation_sandbox_id in strand_c::creation_evidence_requires_exact_id_and_linkage
}

pub fn check_creation_publishable(accepted: &str)
    requires accepted.spec_bytes() == seq![115u8, 98u8, 120u8, 95u8, 97u8],
{
    let direct = permits_created(accepted, true, false);
    let linked = permits_created(accepted, false, true);
    let absent = permits_created(accepted, false, false);
    assert(direct && linked && !absent); // checks creation_publishable with creation_evidence_client::check_creation_publishable in strand_c::creation_evidence_requires_exact_id_and_linkage
}

pub fn check_linked_pending() {
    proof! {
        reveal_strlit("ready");
        reveal_strlit("failed");
        reveal_strlit("settled");
        reveal_strlit("queued");
        reveal_strlit("running");
        reveal_strlit("waiting_for_connection");
    }
    let ready = linked_pending("ready");
    let failed = linked_pending("failed");
    let settled = linked_pending("settled");
    assert(ready is InProgress && failed is RecoveryRequired && settled is InvalidOperationStatus); // checks creation_linked_pending with creation_evidence_client::check_linked_pending in strand_c::pending_evidence_uses_the_stored_status_or_live_lease
}

pub fn check_unlinked_pending(expiry: i64, now: i64) {
    let pending = unlinked_pending(expiry, now);
    let exact = unlinked_pending(12, 12);
    let one_left = unlinked_pending(12, 11);
    assert((pending == (now < expiry)) && !exact && one_left); // checks creation_unlinked_pending with creation_evidence_client::check_unlinked_pending in strand_c::pending_evidence_uses_the_stored_status_or_live_lease
}

}

use layer3_adapter::agent_sandbox::retained_native_request_equal;
use layer3_adapter::{same_prepared_volume_receipt, HomeVolumeReceipt};
use vstd::prelude::*;

verus! {

pub fn check_prepared_volume_receipt(l: &HomeVolumeReceipt, r: &HomeVolumeReceipt) {
    let same = same_prepared_volume_receipt(l, r);
    let ghost different_authority = match (&l.native_authority, &r.native_authority) {
        (Some(a), Some(b)) => {
            ||| a.sandbox_uid@ != b.sandbox_uid@ || a.pvc_uid@ != b.pvc_uid@
            ||| a.claim.name@ != b.claim.name@ || a.claim.uid@ != b.claim.uid@
            ||| a.claim.resource_version@ != b.claim.resource_version@
            ||| match (&a.claim.sandbox_name, &b.claim.sandbox_name) {
                (Some(l), Some(r)) => l@ != r@,
                (None, None) => false,
                _ => true,
            }
            ||| !retained_native_request_equal(&a.claim.request, &b.claim.request)
        }
        (None, None) => false,
        _ => true,
    };
    let ghost different = l.volume_id@ != r.volume_id@ || l.request_sha256@ != r.request_sha256@
        || l.storage_reference@ != r.storage_reference@ || l.storage_generation@ != r.storage_generation@
        || different_authority;
    assert(same == !different); // checks prepared_volume_receipt_result with check_prepared_volume_receipt in prepared_volume_receipt_boundary::retained_receipt_refuses_each_identity_change
}

}

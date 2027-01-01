use cma_runtime_wire::{
    home_request_equality::RetainedHomeRequest,
    home_volume::{HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest},
};
use cma_sandbox_domain::retained_runtime_migration::same_migration_home;
use vstd::prelude::*;

verus! {

pub fn check_migration_home<Request: RetainedHomeRequest>(
    left: &HomeVolumeAttachment<Request>, right: &HomeVolumeAttachment<Request>,
) {
    let retained = same_migration_home(left, right);
    assert(retained ==> left.request.policy.capacity_gib == right.request.policy.capacity_gib); // checks migration_home_equality_rule with migration_home_equality_client::check_migration_home in migration_home_equality::both_migration_records_compare_the_complete_original_home
    assert(retained ==> left.receipt.storage_generation@ == right.receipt.storage_generation@);
    assert(retained ==> left.request.volume_id@ == right.request.volume_id@
        && left.receipt.volume_id@ == right.receipt.volume_id@);
    assert(retained ==> (left.receipt.native_authority is Some) == (right.receipt.native_authority is Some));
    assert(left.request.policy.capacity_gib != right.request.policy.capacity_gib ==> !retained);
    assert(left.receipt.storage_generation@ != right.receipt.storage_generation@ ==> !retained);
}

pub fn check_legacy_migration_home<Request: RetainedHomeRequest>() {
    let mut original: HomeVolumeAttachment<Request> = HomeVolumeAttachment {
        request: HomeVolumeRequest {
            volume_id: "home".to_owned(), sandbox_id: "sandbox".to_owned(), scope: None,
            policy: HomeVolumePolicy {
                mode: HomeVolumeMode::LegacySnapshot, storage_class: "class".to_owned(),
                capacity_gib: 30, template_name: "template".to_owned(), template_generation: "1".to_owned(),
            },
        },
        receipt: HomeVolumeReceipt {
            native_authority: None, volume_id: "home".to_owned(), request_sha256: "digest".to_owned(),
            storage_reference: "storage".to_owned(), storage_generation: "1".to_owned(),
        },
    };
    let copy: HomeVolumeAttachment<Request> = HomeVolumeAttachment {
        request: HomeVolumeRequest {
            volume_id: "home".to_owned(), sandbox_id: "sandbox".to_owned(), scope: None,
            policy: HomeVolumePolicy {
                mode: HomeVolumeMode::LegacySnapshot, storage_class: "class".to_owned(),
                capacity_gib: 30, template_name: "template".to_owned(), template_generation: "1".to_owned(),
            },
        },
        receipt: HomeVolumeReceipt {
            native_authority: None, volume_id: "home".to_owned(), request_sha256: "digest".to_owned(),
            storage_reference: "storage".to_owned(), storage_generation: "1".to_owned(),
        },
    };
    let accepted = same_migration_home(&original, &copy);
    original.request.policy.capacity_gib = 31;
    let refused = same_migration_home(&original, &copy);
    assert(accepted && !refused);
}

}

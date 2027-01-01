use cma_core_store::sandbox_transactions::image_update_admission::{
    receiver_epoch,
    rules::{
        image_admission_conflict, image_admission_filter_fields, AdmissionFence,
        ImageAdmissionCheck,
    },
};
use mongodb::bson::doc;

#[test]
fn receiver_epoch_requires_original_member_and_valid_grant() {
    let sandbox = super::legacy_receipts::sandbox("sbx-epoch");
    for row in [
        doc! {},
        doc! { "active_credential_receiver": null },
        doc! { "active_credential_receiver": { "epoch": 3_i32 } },
        doc! { "active_credential_receiver": { "epoch": 4_i64, "member": "current" } },
    ] {
        assert_eq!(receiver_epoch(&row, &sandbox, "current", 4).unwrap(), 4);
    }
    let moved = doc! { "active_credential_receiver": { "epoch": 4_i32, "member": "previous" } };
    assert_eq!(receiver_epoch(&moved, &sandbox, "current", 4).unwrap(), 5);
    for row in [
        doc! { "active_credential_receiver": [] },
        doc! { "active_credential_receiver": { "epoch": "4", "member": "current" } },
        doc! { "active_credential_receiver": { "epoch": 5_i64, "member": "current" } },
        doc! { "active_credential_receiver": { "epoch": 0_i32 } },
        doc! { "active_credential_receiver": { "epoch": 4_i32, "member": "" } },
        doc! { "active_credential_receiver": { "epoch": 4_i32 } },
    ] {
        assert!(
            receiver_epoch(&row, &sandbox, "current", 4).is_err(),
            "{row:?}"
        );
    }
    let overflow = doc! {
        "active_credential_receiver": { "epoch": i64::MAX, "member": "previous" },
    };
    assert!(receiver_epoch(&overflow, &sandbox, "current", i64::MAX).is_err());
    assert!(!image_admission_conflict(AdmissionFence::Current));
    assert!(!image_admission_conflict(AdmissionFence::Superseded));
    assert!(image_admission_conflict(AdmissionFence::Stale));
    let plan = image_admission_filter_fields(4, 17, 23);
    assert!(matches!(
        plan.checks,
        [
            ImageAdmissionCheck::UnchangedLease { path: "$op_lease" },
            ImageAdmissionCheck::UnchangedEpoch {
                path: "$owner_epoch",
                default: 1,
                expected: 4
            },
            ImageAdmissionCheck::Before {
                clock: "$$NOW",
                cutoff_ms: 17
            },
            ImageAdmissionCheck::Before {
                clock: "$$NOW",
                cutoff_ms: 23
            },
        ]
    ));
}

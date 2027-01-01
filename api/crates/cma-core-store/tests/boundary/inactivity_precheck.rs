use cma_core_store::sandbox_storage::inactivity_precheck::document_is_fast_ineligible;
use cma_core_store::sandbox_storage::inactivity_precheck::rules::{
    decode_pause_row, fast_ineligible, fast_ineligible_for_cause, pause_lookup, pause_read_row,
    pause_status, unpinned_pause, DesktopFence, PauseSnapshot, PauseStatus,
};
use cma_sandbox_domain::status::SandboxStatus;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::{
    InactivityPauseCause, SandboxInactivityPauseRequest, SandboxStoreError,
};
use mongodb::bson::doc;

#[test]
fn a_pinned_policy_defers_the_precheck() {
    assert!(unpinned_pause(None));
    assert!(!unpinned_pause(Some(0)));
    assert!(!unpinned_pause(Some(u64::MAX)));
}

#[test]
fn distinguishes_keep_alive_from_other_maintenance_evidence() {
    let active = |always_on| PauseSnapshot {
        sandbox_id: "retained",
        status: PauseStatus::Active,
        always_on,
        last_seq: None,
        desktop_fence: DesktopFence::Other,
    };
    assert!(fast_ineligible("retained", true, active(Some(true))));
    assert!(!fast_ineligible("retained", true, active(Some(false))));
    assert!(!fast_ineligible("retained", false, active(Some(true))));
    assert!(!fast_ineligible("another", true, active(Some(true))));

    let other = |last_seq, desktop_fence| PauseSnapshot {
        sandbox_id: "retained",
        status: PauseStatus::Other,
        always_on: None,
        last_seq,
        desktop_fence,
    };
    assert!(fast_ineligible(
        "retained",
        false,
        other(Some(0), DesktopFence::Integer(0))
    ));
    assert!(!fast_ineligible(
        "retained",
        false,
        other(Some(0), DesktopFence::Integer(-1))
    ));
    assert!(!fast_ineligible(
        "retained",
        false,
        other(Some(-1), DesktopFence::Absent)
    ));
    assert!(!fast_ineligible(
        "retained",
        false,
        other(None, DesktopFence::Absent)
    ));
}

#[test]
fn lookup_preserves_the_requested_id_only_when_unpinned() {
    assert_eq!(
        pause_lookup(None, "sbx_requested"),
        Some(("_id", "sbx_requested"))
    );
    assert_eq!(pause_lookup(Some(0), "sbx_requested"), None);
    assert_eq!(pause_lookup(Some(u64::MAX), "sbx_requested"), None);
}

#[test]
fn only_a_present_successful_read_supplies_a_document() {
    let document = doc! { "_id": "sbx_requested", "last_seq": 19_i64 };
    assert_eq!(
        pause_read_row(Ok::<_, &str>(Some(document.clone()))),
        Some(document)
    );
    assert!(pause_read_row::<u32, &str>(Ok(None)).is_none());
    assert!(pause_read_row::<u32, &str>(Err("read failed")).is_none());
}

#[test]
fn a_pinned_revision_skips_decoding_and_an_invalid_row_falls_through() {
    let document = doc! { "_id": "sbx_requested", "last_seq": 19_i64 };
    assert_eq!(
        decode_pause_row(None, &document, |row| {
            assert!(std::ptr::eq(row, &document));
            row.get_i64("last_seq")
        }),
        Some(19)
    );
    assert_eq!(
        decode_pause_row(None, &document, |row| row.get_i64("_id")),
        None
    );
    assert_eq!(
        decode_pause_row::<_, i64, &str>(Some(0), &document, |_| panic!("pinned request decoded")),
        None
    );
}

#[test]
fn only_active_and_pausing_have_dedicated_status_classes() {
    assert!(matches!(
        pause_status(SandboxStatus::Active),
        PauseStatus::Active
    ));
    assert!(matches!(
        pause_status(SandboxStatus::Pausing),
        PauseStatus::Pausing
    ));
    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ] {
        assert!(
            matches!(pause_status(status), PauseStatus::Other),
            "{status:?}"
        );
    }
}

#[test]
fn the_document_precheck_falls_through_for_pinned_or_undecodable_rows() {
    let document = doc! { "_id": "sbx_requested", "last_seq": 19_i64 };
    let mut request = SandboxInactivityPauseRequest {
        sandbox_id: SandboxId("sbx_requested".into()),
        requested_at: "2026-12-31T00:00:00Z".into(),
        pause_after_seconds: 1_800,
        auto_pause_enabled: true,
        expected_policy_revision: Some(0),
        cause: InactivityPauseCause::Inactivity,
    };
    assert!(!document_is_fast_ineligible(&document, &request, |_| {
        panic!("pinned request decoded")
    }));
    request.expected_policy_revision = None;
    assert!(!document_is_fast_ineligible(&document, &request, |row| {
        assert_eq!(row, &doc! { "_id": "sbx_requested", "last_seq": 19_i64 });
        Err(SandboxStoreError::Corrupt("invalid stored row".into()))
    }));
}

#[test]
fn only_spend_stop_bypasses_the_explicit_keep_alive_override() {
    let row = || PauseSnapshot {
        sandbox_id: "sbx_requested",
        status: PauseStatus::Active,
        always_on: Some(true),
        last_seq: None,
        desktop_fence: DesktopFence::Other,
    };
    assert!(fast_ineligible_for_cause(
        "sbx_requested",
        InactivityPauseCause::Inactivity,
        row(),
    ));
    assert!(fast_ineligible_for_cause(
        "sbx_requested",
        InactivityPauseCause::OperatorInactivity,
        row(),
    ));
    assert!(!fast_ineligible_for_cause(
        "sbx_requested",
        InactivityPauseCause::PlatformSpendStop,
        row(),
    ));
}

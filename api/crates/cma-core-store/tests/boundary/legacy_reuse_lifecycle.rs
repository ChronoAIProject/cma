use cma_core_store::legacy_reuse_lifecycle::{
    reuse_filter,
    rules::{phase_from_status, requires_pending_check, Phase},
};
use mongodb::bson::doc;

#[test]
fn only_active_pause_or_rotation_checks_for_reuse() {
    for current in [Phase::Active, Phase::Pausing, Phase::Rotating, Phase::Other] {
        for next in [Phase::Active, Phase::Pausing, Phase::Rotating, Phase::Other] {
            assert_eq!(
                requires_pending_check(current, next),
                current == Phase::Active && [Phase::Pausing, Phase::Rotating].contains(&next)
            );
        }
    }
}

#[test]
fn reuse_filter_preserves_sandbox_and_unfinished_phase() {
    assert_eq!(
        reuse_filter("sandbox-requested"),
        doc! {
            "record.placement.target.sandbox_id": "sandbox-requested",
            "channel_reuse": {"$exists": true},
            "channel_reuse.phase": {"$ne": "ready"},
        }
    );
}

#[test]
fn original_sandbox_statuses_keep_their_reuse_phase() {
    use cma_sandbox_domain::status::SandboxStatus;
    for (status, expected) in [
        (SandboxStatus::Provisioning, Phase::Other),
        (SandboxStatus::Active, Phase::Active),
        (SandboxStatus::Pausing, Phase::Pausing),
        (SandboxStatus::Paused, Phase::Other),
        (SandboxStatus::Reviving, Phase::Other),
        (SandboxStatus::Rotating, Phase::Rotating),
        (SandboxStatus::Retiring, Phase::Other),
        (SandboxStatus::Failed, Phase::Other),
        (SandboxStatus::Retired, Phase::Other),
    ] {
        assert_eq!(phase_from_status(status), expected);
        assert_eq!(Phase::from(status), expected);
    }
}

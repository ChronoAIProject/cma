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

#[tokio::test]
async fn a_pending_reuse_is_read_once_on_the_callers_session() {
    use super::{
        scripted_peer::{batch, Peer},
        retained_decisions::sandbox,
    };
    use cma_core_store::CoreStore;
    use layer2_core::sandbox::SandboxStatus;

    let peer = Peer::start([]).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let mut session = peer.client.start_session().await.unwrap();
    let session_id = session.id().clone();
    let at = |status| {
        let mut sandbox = sandbox();
        sandbox.status = status;
        sandbox
    };
    let active = at(SandboxStatus::Active);
    for (next, rows, blocks) in [
        (SandboxStatus::Pausing, vec![doc! {"_id": "alloc"}], true),
        (SandboxStatus::Rotating, vec![], false),
    ] {
        peer.plan([batch("bridge_allocations", rows)]);
        let actual = store
            .legacy_reuse_blocks_quiescence(&active, &at(next), &mut session)
            .await
            .unwrap();
        assert_eq!(actual, blocks);
        let commands = peer.commands();
        let [command] = commands.as_slice() else {
            panic!("expected one read, got {commands:?}");
        };
        assert_eq!(command.get_str("find").unwrap(), "bridge_allocations");
        assert_eq!(
            command.get_document("filter").unwrap(),
            &reuse_filter(active.id.as_str())
        );
        assert_eq!(
            command.get_document("projection").unwrap(),
            &doc! {"_id": 1}
        );
        assert_eq!(command.get_i64("limit").unwrap(), 1);
        assert_eq!(command.get_document("lsid").unwrap(), &session_id);
        assert_eq!(
            command.get_document("readConcern").unwrap(),
            &doc! {"level": "majority"}
        );
    }

    // A transition that keeps the Sandbox available asks nothing.
    let unchanged = store
        .legacy_reuse_blocks_quiescence(&active, &active, &mut session)
        .await
        .unwrap();
    assert!(!unchanged);
    assert!(peer.commands().is_empty());

    peer.plan([doc! {"ok": 0, "code": 8241_i32, "errmsg": "fixture refusal"}]);
    assert!(store
        .pending_legacy_reuse(&active.id, &mut session)
        .await
        .is_err());
    assert_eq!(peer.commands().len(), 1);
}

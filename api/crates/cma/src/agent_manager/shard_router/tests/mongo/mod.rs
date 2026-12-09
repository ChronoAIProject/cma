use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

use super::{member, sample, ShardRouter, ShardView};

mod agent_lane;
mod command_witness;
mod mongo_fixture;
mod outbox_lane;
mod rank_zero;
mod sandbox_lane;
mod workspace_lane;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn only_rank_zero_lists_orphans_after_leader_loss() {
    rank_zero::assert_rank_zero_inventory().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sandbox_workspace_and_reconciliation_scoped_store_witness() {
    workspace_lane::assert_workspace_rebalance().await;
    for count in [1, 3, 8] {
        let view = local_view(count);
        let scope = view.work_scope().unwrap();
        sandbox_lane::assert_sandbox_lane(&scope, count).await;
        workspace_lane::assert_workspace_and_reconciliation(&scope, count).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn agent_scoped_startup_store_witness() {
    for count in [1, 3, 8] {
        let view = local_view(count);
        let scope = view.work_scope().unwrap();
        agent_lane::assert_agent_lane(&scope, count).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn outbox_scoped_debt_store_witness() {
    for count in [1, 3, 8] {
        let view = local_view(count);
        let scope = view.work_scope().unwrap();
        outbox_lane::assert_outbox_lane(&scope, count).await;
    }
}

fn local_view(member_count: usize) -> Arc<ShardView> {
    let router = ShardRouter::new("member-a".into());
    let now = Instant::now();
    let members = (b'a'..)
        .take(member_count)
        .map(|suffix| {
            let mut value = member(&format!("member-{}", char::from(suffix)));
            value.expires_at_ms = 120_001;
            value
        })
        .collect();
    let mut update = sample(now, 1, 1, members);
    if let layer2_core::agent_ownership::MembershipUpdate::Confirmed(confirmation) = &mut update {
        confirmation.valid_until = now + Duration::from_secs(120);
    }
    router.replace_membership(&update, now).unwrap();
    router.snapshot(now).unwrap()
}

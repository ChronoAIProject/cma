use cma_operation_runner::agent_ownership::{
    coordinator_reconciliation::{
        foreign_reconciliation_defer_until, observe_page_owners,
        reconciliation_skips_allow_observation, ReconciliationOwner, ReconciliationSource,
    },
    OwnershipToken,
};
use cma_sandbox_domain::ownership::{OwnershipError, PROTOCOL_VERSION};
use cma_types::AgentId;
use std::{collections::BTreeSet, sync::Mutex, time::Duration};
use tokio::time::Instant;

#[test]
fn reconciliation_requires_a_current_membership_tick() {
    assert!(reconciliation_skips_allow_observation(0));
    assert!(!reconciliation_skips_allow_observation(1));
    assert!(!reconciliation_skips_allow_observation(u32::MAX));
}

struct Source {
    calls: Mutex<Vec<&'static str>>,
    rows: Mutex<Vec<ReconciliationOwner>>,
}

impl ReconciliationSource for Source {
    fn reconciliation_observation_ready(&self) -> bool {
        self.calls.lock().unwrap().push("ready");
        true
    }

    fn untracked_candidates<'a>(
        &self,
        candidates: impl IntoIterator<Item = &'a AgentId>,
    ) -> BTreeSet<AgentId> {
        self.calls.lock().unwrap().push("untracked");
        candidates.into_iter().cloned().collect()
    }

    async fn reconciliation_owners(
        &self,
        ids: &[&AgentId],
    ) -> Result<Vec<ReconciliationOwner>, OwnershipError> {
        assert_eq!(
            ids.iter().map(|id| id.as_str()).collect::<Vec<_>>(),
            ["absent", "first", "live", "timed"],
        );
        self.calls.lock().unwrap().push("read");
        Ok(std::mem::take(&mut self.rows.lock().unwrap()))
    }

    fn has_tracked_slot(&self, _id: &AgentId) -> bool {
        self.calls.lock().unwrap().push("slot");
        false
    }
}

#[tokio::test(start_paused = true)]
async fn reconciliation_page_checks_first_row_and_consumes_each_live_observation_once() {
    let absent = AgentId("absent".into());
    let first = AgentId("first".into());
    let live = AgentId("live".into());
    let timed = AgentId("timed".into());
    let row = |agent: &AgentId, instance: &str, remaining_ms| ReconciliationOwner {
        token: OwnershipToken {
            agent_id: agent.clone(),
            instance_id: instance.into(),
            epoch: 7,
            protocol: PROTOCOL_VERSION,
        },
        remaining_ms,
    };
    let source = Source {
        calls: Mutex::new(Vec::new()),
        rows: Mutex::new(vec![
            row(&first, "self", 5),
            row(&first, "peer", 5),
            row(&live, "peer", 5),
            row(&timed, "peer", 5),
        ]),
    };
    let queried_at = Instant::now();
    let mut page =
        observe_page_owners(&source, "self", [&first, &timed, &absent, &live], None).await;
    assert_eq!(page.unowned(), &BTreeSet::from([absent]));
    assert_eq!(
        foreign_reconciliation_defer_until(&source, &mut page, &first),
        None
    );
    assert_eq!(
        foreign_reconciliation_defer_until(&source, &mut page, &live),
        Some(queried_at + Duration::from_millis(5)),
    );
    assert_eq!(
        foreign_reconciliation_defer_until(&source, &mut page, &live),
        None
    );
    tokio::time::advance(Duration::from_millis(5)).await;
    assert_eq!(
        foreign_reconciliation_defer_until(&source, &mut page, &timed),
        None
    );
    assert_eq!(
        *source.calls.lock().unwrap(),
        ["ready", "untracked", "read", "ready", "slot"]
    );
}

use cma_operation_runner::agent_ownership::{
    coordinator_reconciliation::{
        foreign_reconciliation_defer_until, observe_page_owners, reconciliation_deferral,
        reconciliation_is_observed, reconciliation_page_plan, reconciliation_read_page,
        reconciliation_skips_allow_observation, ReconciliationDeferral, ReconciliationOwner,
        ReconciliationPage, ReconciliationSource,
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
    readiness: Mutex<bool>,
    tracked: Mutex<bool>,
    expected_ids: &'static [&'static str],
    reply: Mutex<Option<Result<Vec<ReconciliationOwner>, OwnershipError>>>,
}

impl ReconciliationSource for Source {
    fn reconciliation_observation_ready(&self) -> bool {
        self.calls.lock().unwrap().push("ready");
        *self.readiness.lock().unwrap()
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
            self.expected_ids,
        );
        self.calls.lock().unwrap().push("read");
        let reply = self.reply.lock().unwrap().take();
        match reply {
            Some(reply) => reply,
            None => std::future::pending().await,
        }
    }

    fn has_tracked_slot(&self, _id: &AgentId) -> bool {
        self.calls.lock().unwrap().push("slot");
        *self.tracked.lock().unwrap()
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
        readiness: Mutex::new(true),
        tracked: Mutex::new(false),
        expected_ids: &["absent", "first", "live", "timed"],
        reply: Mutex::new(Some(Ok(vec![
            row(&first, "self", 5),
            row(&first, "peer", 5),
            row(&live, "peer", 5),
            row(&timed, "peer", 5),
        ]))),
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

#[tokio::test(start_paused = true)]
async fn reconciliation_page_preserves_empty_success_and_skips_unavailable_reads() {
    use ReconciliationPage::*;
    assert_eq!(reconciliation_page_plan(false, None, Some(7)), Skip);
    assert_eq!(reconciliation_page_plan(true, None, Some(7)), CollectCandidates);
    assert_eq!(reconciliation_page_plan(true, Some(true), Some(7)), Skip);
    assert_eq!(reconciliation_page_plan(true, Some(false), Some(7)), UseSupplied(7));
    assert_eq!(reconciliation_page_plan::<u8>(true, Some(false), None), ReadOwners);
    assert_eq!(reconciliation_read_page(Some(Ok::<_, u8>(Vec::<u8>::new()))), Some(Vec::new()));
    assert_eq!(reconciliation_read_page::<Vec<u8>, _>(Some(Err(7))), None);
    assert_eq!(reconciliation_read_page::<Vec<u8>, u8>(None), None);

    let id = AgentId("agent".into());
    let source = Source {
        calls: Mutex::new(Vec::new()),
        readiness: Mutex::new(false),
        tracked: Mutex::new(false),
        expected_ids: &["agent"],
        reply: Mutex::new(None),
    };
    let page = observe_page_owners(&source, "self", [&id], Some((Instant::now(), vec![]))).await;
    assert!(page.unowned().is_empty());
    assert_eq!(*source.calls.lock().unwrap(), ["ready"]);
    *source.readiness.lock().unwrap() = true;

    source.calls.lock().unwrap().clear();
    let page = observe_page_owners(&source, "self", [], Some((Instant::now(), vec![]))).await;
    assert!(page.unowned().is_empty());
    assert_eq!(*source.calls.lock().unwrap(), ["ready", "untracked"]);

    source.calls.lock().unwrap().clear();
    let page = observe_page_owners(&source, "self", [&id], Some((Instant::now(), vec![]))).await;
    assert_eq!(page.unowned(), &BTreeSet::from([id.clone()]));
    assert_eq!(*source.calls.lock().unwrap(), ["ready", "untracked"]);

    for (reply, complete) in [
        (Some(Ok(vec![])), true),
        (Some(Err(OwnershipError::Unavailable("store".into()))), false),
        (None, false),
    ] {
        source.calls.lock().unwrap().clear();
        *source.reply.lock().unwrap() = reply;
        let page = observe_page_owners(&source, "self", [&id], None).await;
        assert_eq!(page.unowned().contains(&id), complete);
        assert_eq!(*source.calls.lock().unwrap(), ["ready", "untracked", "read"]);
    }
}

#[tokio::test(start_paused = true)]
async fn reconciliation_deferral_requires_current_readiness_and_no_tracked_slot() {
    use ReconciliationDeferral::*;
    assert_eq!(reconciliation_deferral(Some(7), None, None, None), SampleSpan(7));
    assert_eq!(reconciliation_deferral(Some(7), Some(0), None, None), Skip);
    assert_eq!(reconciliation_deferral(Some(7), Some(1), None, None), ReadReadiness);
    assert_eq!(
        reconciliation_deferral(Some(7), Some(1), Some(true), None),
        ReadTrackedSlot
    );
    assert_eq!(
        reconciliation_deferral(Some(7), Some(1), Some(true), Some(false)),
        DeferUntil(7)
    );

    let id = AgentId("agent".into());
    let source = Source {
        calls: Mutex::new(Vec::new()),
        readiness: Mutex::new(true),
        tracked: Mutex::new(false),
        expected_ids: &[],
        reply: Mutex::new(None),
    };
    for (ready, tracked, expected_calls) in [
        (false, false, &["ready"][..]),
        (true, true, &["ready", "slot"][..]),
    ] {
        *source.readiness.lock().unwrap() = true;
        let sampled = Instant::now();
        let row = ReconciliationOwner {
            token: OwnershipToken {
                agent_id: id.clone(),
                instance_id: "peer".into(),
                epoch: 7,
                protocol: PROTOCOL_VERSION,
            },
            remaining_ms: 5,
        };
        let mut page = observe_page_owners(&source, "self", [&id], Some((sampled, vec![row]))).await;
        *source.readiness.lock().unwrap() = ready;
        *source.tracked.lock().unwrap() = tracked;
        source.calls.lock().unwrap().clear();
        assert_eq!(foreign_reconciliation_defer_until(&source, &mut page, &id), None);
        *source.readiness.lock().unwrap() = true;
        *source.tracked.lock().unwrap() = false;
        assert_eq!(foreign_reconciliation_defer_until(&source, &mut page, &id), None);
        assert_eq!(*source.calls.lock().unwrap(), expected_calls);
    }
}

#[test]
fn only_a_serving_member_without_a_skip_observes() {
    assert!(reconciliation_is_observed(true, 0));
    for (serving, skipped) in [(false, 0), (true, 1), (true, u32::MAX), (false, 1)] {
        assert!(!reconciliation_is_observed(serving, skipped));
    }
}

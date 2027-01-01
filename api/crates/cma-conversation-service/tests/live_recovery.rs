use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::Duration;

use cma_conversation_service::live_recovery::{
    await_missing_attachment, missing_attachment, reconnect_retained, retire,
    LiveAgentAttachmentIdentity, OnDemandAttachments, RetirementState,
};
use cma_conversation_service::live_recovery_selection::{AttachmentIdentity, ConnectionEnd};
use cma_conversation_service::missing_recovery::MissingRecovery;
use layer2_core::{sandbox::AgentRuntimeError, AgentId};
use tokio::sync::{broadcast, Notify};

#[derive(Default)]
struct Registry {
    // The entries use the fixture's conversation, generation and fence.
    published: Option<(u64, bool)>,
    staged: Option<(u64, bool)>,
    watermark: Option<(u64, u64, bool)>,
    trace: RefCell<Vec<&'static str>>,
}

fn receipt(nonce: u64) -> AttachmentIdentity<'static> {
    AttachmentIdentity {
        conversation: "retained",
        generation: 6,
        fence: 9,
        nonce,
    }
}

fn attachment() -> LiveAgentAttachmentIdentity {
    LiveAgentAttachmentIdentity {
        agent_id: AgentId("agent-recovery".into()),
        conversation_id: "retained".into(),
        runtime_generation: 6,
        authority_fence: 9,
        nonce: 12,
    }
}

impl RetirementState for Registry {
    fn published(&self, agent: &AgentId) -> Option<(AttachmentIdentity<'_>, bool)> {
        assert_eq!(agent.as_str(), "agent-recovery");
        self.trace.borrow_mut().push("published");
        self.published
            .map(|(nonce, visible)| (receipt(nonce), visible))
    }

    fn staged(&self, agent: &AgentId) -> Option<(AttachmentIdentity<'_>, bool)> {
        assert_eq!(agent.as_str(), "agent-recovery");
        self.trace.borrow_mut().push("staged");
        self.staged
            .map(|(nonce, activated)| (receipt(nonce), activated))
    }

    fn watermark(&self, agent: &AgentId) -> Option<(u64, u64, bool)> {
        assert_eq!(agent.as_str(), "agent-recovery");
        self.trace.borrow_mut().push("watermark");
        self.watermark
    }

    fn fence_recorder(&mut self, attachment: &LiveAgentAttachmentIdentity) {
        assert_eq!(attachment.agent_id.as_str(), "agent-recovery");
        assert_eq!(
            (attachment.runtime_generation, attachment.authority_fence),
            (6, 9)
        );
        self.trace.get_mut().push("fence recorder");
    }

    fn fence_authority(&mut self, attachment: &LiveAgentAttachmentIdentity) {
        assert_eq!(attachment.agent_id.as_str(), "agent-recovery");
        assert_eq!(
            (attachment.runtime_generation, attachment.authority_fence),
            (6, 9)
        );
        self.trace.get_mut().push("fence authority");
    }

    fn remove_published(&mut self, agent: &AgentId) {
        assert_eq!(agent.as_str(), "agent-recovery");
        self.trace.get_mut().push("remove published");
        self.published = None;
    }

    fn remove_staged(&mut self, agent: &AgentId) {
        assert_eq!(agent.as_str(), "agent-recovery");
        self.trace.get_mut().push("remove staged");
        self.staged = None;
    }
}

#[test]
fn exact_published_receipt_skips_staging_and_uses_the_source_fence() {
    for (source, fence) in [
        (ConnectionEnd::Recorder, "fence recorder"),
        (ConnectionEnd::ReconnectRequest, "fence authority"),
    ] {
        let mut registry = Registry {
            published: Some((12, true)),
            staged: Some((12, false)),
            watermark: Some((6, 9, false)),
            ..Registry::default()
        };
        let reads = Cell::new(0);
        let handler = retire(&mut registry, &attachment(), source, || {
            reads.set(reads.get() + 1);
            Some("existing handler")
        });
        assert_eq!(handler, Some("existing handler"));
        assert_eq!(reads.get(), 1);
        assert_eq!(
            registry.trace.into_inner(),
            ["published", "watermark", fence, "remove published"]
        );
        assert_eq!(registry.staged, Some((12, false)));
        assert_eq!(registry.published, None);
    }
}

#[test]
fn stale_authority_and_opening_stages_do_not_read_the_loss_handler() {
    let mut registry = Registry {
        published: Some((12, true)),
        staged: Some((12, false)),
        watermark: Some((6, 10, false)),
        ..Registry::default()
    };
    let read_handler = || -> Option<()> { panic!("loss handler must not be read") };
    assert_eq!(
        retire(
            &mut registry,
            &attachment(),
            ConnectionEnd::Recorder,
            read_handler
        ),
        None
    );
    assert_eq!(
        registry.trace.replace(Vec::new()),
        ["published", "watermark", "remove published"]
    );
    registry.published = Some((13, true));
    assert_eq!(
        retire(
            &mut registry,
            &attachment(),
            ConnectionEnd::Recorder,
            read_handler
        ),
        None
    );
    assert_eq!(
        registry.trace.replace(Vec::new()),
        ["published", "staged", "fence authority", "remove staged"]
    );
    assert_eq!(registry.published, Some((13, true)));
    assert_eq!(registry.staged, None);

    registry.staged = Some((12, true));
    assert_eq!(
        retire(
            &mut registry,
            &attachment(),
            ConnectionEnd::Recorder,
            read_handler
        ),
        None
    );
    assert_eq!(registry.trace.into_inner(), ["published", "staged"]);
    assert_eq!(registry.staged, Some((12, true)));
}

#[test]
fn stale_reconnect_target_skips_writer_comparison() {
    assert!(matches!(
        reconnect_retained(("retained", 5), ("retained", 6), || panic!(
            "stale writer read"
        )),
        Err(AgentRuntimeError::StaleGeneration)
    ));
    assert!(matches!(
        reconnect_retained(("retained", 6), ("retained", 6), || Some(false)),
        Err(AgentRuntimeError::StaleGeneration)
    ));
    assert!(matches!(
        reconnect_retained(("retained", 6), ("retained", 6), || Some(true)),
        Ok(ConnectionEnd::Recorder)
    ));
    assert!(matches!(
        reconnect_retained(("retained", 6), ("retained", 6), || None),
        Ok(ConnectionEnd::ReconnectRequest)
    ));
}

#[tokio::test(start_paused = true)]
async fn pending_demand_expires_at_120_seconds_without_a_retry_extending_it() {
    let agent = attachment().agent_id;
    let wake = Arc::new(Notify::new());
    let demand = OnDemandAttachments::new(wake.clone());
    let schedules = Cell::new(0);
    let schedule = || async {
        schedules.set(schedules.get() + 1);
        MissingRecovery::ReconciliationPending
    };
    missing_attachment(&agent, Some(&demand), schedule).await;
    wake.notified().await;
    tokio::time::advance(Duration::from_secs(119)).await;
    missing_attachment(&agent, Some(&demand), schedule).await;
    assert!(demand.is_requested(&agent));
    assert_eq!(schedules.get(), 1);
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(!demand.is_requested(&agent));

    missing_attachment(&agent, Some(&demand), || async {
        MissingRecovery::AlreadyScheduled
    })
    .await;
    assert!(!demand.is_requested(&agent));
    missing_attachment(&agent, Some(&demand), schedule).await;
    assert_eq!(schedules.get(), 2);
    assert!(demand.is_requested(&agent));
    demand.clear(&agent);
    assert!(!demand.is_requested(&agent));
}

#[tokio::test(start_paused = true)]
async fn pending_wait_subscribes_before_scheduling_and_rechecks_after_wake() {
    let agent = attachment().agent_id;
    let wake = Arc::new(Notify::new());
    let demand = OnDemandAttachments::new(wake.clone());
    let (events, _) = broadcast::channel(1);
    let rechecks = Cell::new(0);
    await_missing_attachment(
        &agent,
        Some(&demand),
        Some(&events),
        || async {
            assert_eq!(events.send(agent.clone()).unwrap(), 1);
            MissingRecovery::ReconciliationPending
        },
        || {
            || {
                let checks = rechecks.get() + 1;
                rechecks.set(checks);
                checks == 2
            }
        },
    )
    .await;
    assert_eq!(rechecks.get(), 2);
    assert!(demand.is_requested(&agent));
    wake.notified().await;

    demand.clear(&agent);
    await_missing_attachment(
        &agent,
        Some(&demand),
        Some(&events),
        || async { MissingRecovery::Attached },
        || || panic!("an attached receiver needs no recheck"),
    )
    .await;
    assert!(!demand.is_requested(&agent));
}

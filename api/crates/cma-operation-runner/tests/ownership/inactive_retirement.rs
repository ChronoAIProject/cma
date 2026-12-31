use cma_operation_runner::{
    receiver_maintenance::ReceiverRetirementFacts,
    retirement::{
        inactive_handoff, inactive_retirement_may_read, retire_inactive, InactiveHandoff,
        InactiveRetirementPort,
    },
};
use cma_sandbox_domain::{ownership::OwnershipError, status::AgentStatus};
use cma_types::AgentId;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::time::Instant;

#[test]
fn inactive_retirement_reads_only_nonretiring_receivers() {
    assert!(inactive_retirement_may_read(Some(false)));
    assert!(!inactive_retirement_may_read(Some(true)));
    assert!(!inactive_retirement_may_read(None));
}

#[test]
fn inactive_handoff_preserves_confirmation_and_error() {
    assert_eq!(
        inactive_handoff::<u8>(Ok(true)),
        InactiveHandoff::ClearTiming
    );
    assert_eq!(
        inactive_handoff::<u8>(Ok(false)),
        InactiveHandoff::KeepTiming
    );
    assert_eq!(inactive_handoff(Err(83)), InactiveHandoff::Contain(83));
}

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Retain(Vec<String>),
    Read(String),
    Due(String, bool),
    Detach(String),
    Handoff(String),
    Contain(String, String),
    Clear(String),
}

#[derive(Default)]
struct RecordingPort {
    events: Mutex<Vec<Event>>,
}

impl RecordingPort {
    fn record(&self, event: Event) {
        self.events.lock().unwrap().push(event);
    }
}

struct RecordedAuthority {
    id: AgentId,
    cancelled: bool,
    retiring: bool,
}

impl InactiveRetirementPort for RecordingPort {
    type Authority = RecordedAuthority;
    type AgentSnapshot = AgentStatus;
    type ReadError = &'static str;
    type HandoffError = &'static str;

    fn retain_timings(&self, owned: &[Arc<RecordedAuthority>]) {
        self.record(Event::Retain(
            owned.iter().map(|owner| owner.id.0.clone()).collect(),
        ));
    }

    fn agent_id<'a>(&self, authority: &'a RecordedAuthority) -> &'a AgentId {
        &authority.id
    }

    fn receiver_cancelled(&self, authority: &RecordedAuthority) -> bool {
        authority.cancelled
    }

    fn is_retiring(&self, authority: &RecordedAuthority) -> bool {
        assert!(
            !authority.cancelled,
            "cancelled receivers bypass the retirement sample"
        );
        authority.retiring
    }

    async fn read_agent<'a>(
        &'a self,
        id: &'a AgentId,
    ) -> Result<Option<AgentStatus>, &'static str> {
        self.record(Event::Read(id.0.clone()));
        match id.as_str() {
            "absent" => Ok(None),
            "timeout" => std::future::pending().await,
            "unavailable" => Err("store offline"),
            "working" => Ok(Some(AgentStatus::Working)),
            _ => Ok(Some(AgentStatus::Stopped)),
        }
    }

    fn retirement_facts(&self, status: &AgentStatus) -> ReceiverRetirementFacts<(), ()> {
        ReceiverRetirementFacts {
            status: *status,
            active_turn: None,
            stop_request: None,
            operation: None,
            cleanup_count: 0,
        }
    }

    fn retirement_due(&self, owner: &RecordedAuthority, inactive: bool) -> bool {
        self.record(Event::Due(owner.id.0.clone(), inactive));
        inactive
    }

    fn detach_owner(&self, owner: &RecordedAuthority) {
        self.record(Event::Detach(owner.id.0.clone()));
    }

    async fn handoff(&self, owner: &Arc<RecordedAuthority>) -> Result<bool, &'static str> {
        let id = &owner.id;
        self.record(Event::Handoff(id.0.clone()));
        match id.as_str() {
            "pending" => Ok(false),
            "refused" => Err("unconfirmed stop"),
            _ => Ok(true),
        }
    }

    fn contain_handoff_failure(
        &self,
        owner: &Arc<RecordedAuthority>,
        error: &'static str,
    ) -> Result<(), OwnershipError> {
        self.record(Event::Contain(owner.id.0.clone(), error.into()));
        Err(OwnershipError::Stale)
    }

    fn clear_timing(&self, owner: &RecordedAuthority) {
        self.record(Event::Clear(owner.id.0.clone()));
    }
}

#[tokio::test(start_paused = true)]
async fn inactive_retirement_preserves_effect_order() {
    use Event::*;

    let started = Instant::now();
    let ids = [
        "retiring",
        "timeout",
        "working",
        "unavailable",
        "absent",
        "pending",
        "refused",
        "after",
    ];
    let owned = ids.map(|id| {
        Arc::new(RecordedAuthority {
            id: AgentId(id.into()),
            cancelled: false,
            retiring: id == "retiring",
        })
    });
    let cancelled = Arc::new(RecordedAuthority {
        id: AgentId("cancelled".into()),
        cancelled: true,
        retiring: false,
    });
    let cancelled_port = RecordingPort::default();
    assert_eq!(
        retire_inactive(&cancelled_port, &[cancelled], &AtomicUsize::new(0)).await,
        Ok(())
    );
    assert_eq!(
        cancelled_port.events.into_inner().unwrap(),
        vec![Retain(vec!["cancelled".into()])]
    );
    let cursor = AtomicUsize::new(0);
    let port = RecordingPort::default();
    let ownership = || Retain(ids.map(String::from).into());
    assert_eq!(retire_inactive(&port, &[], &cursor).await, Ok(()));
    assert_eq!(cursor.load(Ordering::Relaxed), 0);
    assert_eq!(retire_inactive(&port, &owned, &cursor).await, Ok(()));
    assert_eq!(cursor.load(Ordering::Relaxed), 4);
    assert_eq!(Instant::now() - started, Duration::from_secs(2));
    assert_eq!(
        retire_inactive(&port, &owned, &cursor).await,
        Err(OwnershipError::Stale)
    );
    assert_eq!(cursor.load(Ordering::Relaxed), 8);
    assert_eq!(
        port.events.into_inner().unwrap(),
        vec![
            Retain(Vec::new()),
            ownership(),
            Read("timeout".into()),
            Read("working".into()),
            Due("working".into(), false),
            Read("unavailable".into()),
            ownership(),
            Read("absent".into()),
            Due("absent".into(), true),
            Detach("absent".into()),
            Handoff("absent".into()),
            Clear("absent".into()),
            Read("pending".into()),
            Due("pending".into(), true),
            Detach("pending".into()),
            Handoff("pending".into()),
            Read("refused".into()),
            Due("refused".into(), true),
            Detach("refused".into()),
            Handoff("refused".into()),
            Contain("refused".into(), "unconfirmed stop".into()),
        ]
    );
}

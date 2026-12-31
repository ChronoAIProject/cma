use cma_operation_runner::{
    receiver_maintenance::{ReceiverRetirementFacts, UnconfirmedRetirementCheck},
    retirement::{
        InactiveHandoff, InactiveRetirementPort, UnconfirmedRetirementPort,
        cooperative_handoff::{CooperativeHandoffPort, handoff_receiver, maintain_handoffs},
        inactive_handoff, inactive_retirement_may_read, recover_unconfirmed_retirements,
        retire_inactive,
    },
};
use cma_sandbox_domain::{ownership::OwnershipError, status::AgentStatus};
use cma_types::AgentId;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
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
    Owned,
    Cancelled,
    Observe(String, UnconfirmedRetirementCheck),
    Forget(String),
    ForgetCancelled(String),
    CancelledHandoffError(String, &'static str),
    CancelledReadError(String, OwnershipError),
    Current(String),
    Eligible(String, Option<AgentStatus>),
    Release(String, Option<AgentStatus>),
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
    owned: Vec<Arc<RecordedAuthority>>,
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
            "refused" | "cancelled-error" => Err("unconfirmed stop"),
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

impl UnconfirmedRetirementPort for RecordingPort {
    async fn owned_receivers(&self) -> Vec<Arc<RecordedAuthority>> {
        self.record(Event::Owned);
        self.owned.clone()
    }

    fn observe_retirement(
        &self,
        authority: &RecordedAuthority,
        check: UnconfirmedRetirementCheck,
    ) -> bool {
        self.record(Event::Observe(authority.id.0.clone(), check));
        match check {
            UnconfirmedRetirementCheck::Retiring => authority.retiring,
            UnconfirmedRetirementCheck::Cancelled => authority.cancelled,
            UnconfirmedRetirementCheck::Current
            | UnconfirmedRetirementCheck::Unpublished
            | UnconfirmedRetirementCheck::Contained => false,
        }
    }

    async fn forget_unconfirmed(
        &self,
        authority: &Arc<RecordedAuthority>,
    ) -> Result<bool, OwnershipError> {
        self.record(Event::Forget(authority.id.0.clone()));
        match authority.id.as_str() {
            "forgotten" => Ok(true),
            "unavailable" => Err(OwnershipError::Unavailable("store offline".into())),
            "definitive" => Err(OwnershipError::Stale),
            _ => Ok(false),
        }
    }

    fn contain_unconfirmed_handoff(
        &self,
        authority: &Arc<RecordedAuthority>,
        error: &'static str,
    ) -> Result<(), OwnershipError> {
        self.contain_handoff_failure(authority, error)
    }
}

impl CooperativeHandoffPort for RecordingPort {
    async fn cancelled_receivers(&self) -> Vec<Arc<RecordedAuthority>> {
        self.record(Event::Cancelled);
        self.owned
            .iter()
            .filter(|owner| owner.cancelled)
            .cloned()
            .collect()
    }

    fn owner_is_current(&self, authority: &RecordedAuthority) -> bool {
        self.record(Event::Current(authority.id.0.clone()));
        authority.id.as_str() != "stale"
    }

    fn cooperative_retirement_eligible(
        &self,
        authority: &RecordedAuthority,
        agent: Option<&AgentStatus>,
    ) -> bool {
        self.record(Event::Eligible(authority.id.0.clone(), agent.copied()));
        authority.id.as_str() != "ineligible"
    }

    async fn release_displaced_lease(
        &self,
        authority: &RecordedAuthority,
        agent: Option<&AgentStatus>,
    ) {
        self.record(Event::Release(authority.id.0.clone(), agent.copied()));
    }

    fn contain_cooperative_handoff(
        &self,
        authority: &Arc<RecordedAuthority>,
        error: &'static str,
    ) -> Result<(), OwnershipError> {
        self.contain_handoff_failure(authority, error)
    }

    fn handoff_ownership_error(&self, error: &'static str) -> OwnershipError {
        OwnershipError::Unavailable(error.into())
    }

    async fn handoff_background(
        &self,
        owner: &Arc<RecordedAuthority>,
    ) -> Result<bool, &'static str> {
        self.handoff(owner).await
    }

    async fn forget_cancelled(
        &self,
        owner: &Arc<RecordedAuthority>,
    ) -> Result<bool, OwnershipError> {
        self.record(Event::ForgetCancelled(owner.id.0.clone()));
        if owner.id.as_str() == "cancelled-error" {
            return Err(OwnershipError::Stale);
        }
        Ok(true)
    }

    fn log_cancelled_handoff_error(&self, owner: &RecordedAuthority, error: &'static str) {
        self.record(Event::CancelledHandoffError(owner.id.0.clone(), error));
    }

    fn log_cancelled_observation_error(&self, owner: &RecordedAuthority, error: &OwnershipError) {
        self.record(Event::CancelledReadError(owner.id.0.clone(), error.clone()));
    }
}

#[tokio::test]
async fn cancelled_handoff_keeps_the_exact_read_and_error() {
    use Event::*;
    let port = RecordingPort::default();
    let scripted = |id: &str, cancelled: bool| {
        Arc::new(RecordedAuthority {
            id: AgentId(id.into()),
            cancelled,
            retiring: false,
        })
    };
    for (id, cancelled, expected) in [
        ("complete", true, Ok(true)),
        ("refused", false, Err("unconfirmed stop")),
        ("refused", true, Ok(true)),
        ("cancelled-error", true, Ok(false)),
    ] {
        assert_eq!(
            handoff_receiver(&port, &scripted(id, cancelled)).await,
            expected
        );
    }
    assert_eq!(
        port.events.into_inner().unwrap(),
        [
            Handoff("complete".into()),
            Handoff("refused".into()),
            Handoff("refused".into()),
            CancelledHandoffError("refused".into(), "unconfirmed stop"),
            ForgetCancelled("refused".into()),
            Handoff("cancelled-error".into()),
            CancelledHandoffError("cancelled-error".into(), "unconfirmed stop"),
            ForgetCancelled("cancelled-error".into()),
            CancelledReadError("cancelled-error".into(), OwnershipError::Stale),
        ],
    );
}

#[tokio::test(start_paused = true)]
async fn cooperative_handoff_keeps_cancelled_and_current_paths_separate() {
    use Event::*;

    let owner = |id: &str| {
        Arc::new(RecordedAuthority {
            id: AgentId(id.into()),
            cancelled: id.starts_with("cancelled"),
            retiring: false,
        })
    };
    let cancelled_error = RecordingPort {
        owned: vec![owner("cancelled-error")],
        ..RecordingPort::default()
    };
    assert_eq!(
        maintain_handoffs(&cancelled_error, vec![owner("after")]).await,
        Err(OwnershipError::Unavailable("unconfirmed stop".into()))
    );
    assert_eq!(
        cancelled_error.events.into_inner().unwrap(),
        vec![
            Cancelled,
            Detach("cancelled-error".into()),
            Handoff("cancelled-error".into())
        ],
    );

    let port = RecordingPort {
        owned: vec![owner("cancelled-complete")],
        ..RecordingPort::default()
    };
    let started = Instant::now();
    let candidates = [
        "stale",
        "timeout",
        "unavailable",
        "ineligible",
        "absent",
        "pending",
        "refused",
        "after",
    ];
    assert_eq!(
        maintain_handoffs(&port, candidates.into_iter().map(owner).collect()).await,
        Err(OwnershipError::Stale)
    );
    assert_eq!(Instant::now() - started, Duration::from_secs(2));
    assert_eq!(
        port.events.into_inner().unwrap(),
        vec![
            Cancelled,
            Detach("cancelled-complete".into()),
            Handoff("cancelled-complete".into()),
            Clear("cancelled-complete".into()),
            Current("stale".into()),
            Current("timeout".into()),
            Read("timeout".into()),
            Current("unavailable".into()),
            Read("unavailable".into()),
            Current("ineligible".into()),
            Read("ineligible".into()),
            Eligible("ineligible".into(), Some(AgentStatus::Stopped)),
            Current("absent".into()),
            Read("absent".into()),
            Eligible("absent".into(), None),
            Release("absent".into(), None),
            Detach("absent".into()),
            Handoff("absent".into()),
            Clear("absent".into()),
            Current("pending".into()),
            Read("pending".into()),
            Eligible("pending".into(), Some(AgentStatus::Stopped)),
            Release("pending".into(), Some(AgentStatus::Stopped)),
            Detach("pending".into()),
            Handoff("pending".into()),
            Current("refused".into()),
            Read("refused".into()),
            Eligible("refused".into(), Some(AgentStatus::Stopped)),
            Release("refused".into(), Some(AgentStatus::Stopped)),
            Detach("refused".into()),
            Handoff("refused".into()),
            Contain("refused".into(), "unconfirmed stop".into()),
        ],
    );
}

#[tokio::test]
async fn unconfirmed_retirement_keeps_custody_and_handoff_order() {
    use Event::*;
    use UnconfirmedRetirementCheck::{Cancelled, Contained, Current, Retiring, Unpublished};

    let cursor = AtomicUsize::new(0);
    let empty = RecordingPort::default();
    assert_eq!(
        recover_unconfirmed_retirements(&empty, &cursor).await,
        Ok(())
    );
    assert_eq!(cursor.load(Ordering::Relaxed), 0);
    assert_eq!(empty.events.into_inner().unwrap(), vec![Owned]);

    let create_owner = |id: &str| {
        Arc::new(RecordedAuthority {
            id: AgentId(id.into()),
            cancelled: id == "cancelled",
            retiring: true,
        })
    };
    let inspected = |id: &str| {
        [Retiring, Cancelled, Current, Unpublished, Contained]
            .map(|check| Observe(id.into(), check))
    };
    let ids = [
        "forgotten",
        "unavailable",
        "pending",
        "refused",
        "definitive",
    ];
    let port = RecordingPort {
        owned: ["cancelled"]
            .into_iter()
            .chain(ids)
            .map(create_owner)
            .collect(),
        ..RecordingPort::default()
    };
    let input = || {
        [
            Owned,
            Observe("cancelled".into(), Retiring),
            Observe("cancelled".into(), Cancelled),
        ]
        .into_iter()
        .chain(ids.into_iter().flat_map(inspected))
    };
    assert_eq!(
        recover_unconfirmed_retirements(&port, &cursor).await,
        Err(OwnershipError::Stale)
    );
    assert_eq!(cursor.load(Ordering::Relaxed), 4);
    assert_eq!(
        std::mem::take(&mut *port.events.lock().unwrap()),
        input()
            .chain([
                Forget("forgotten".into()),
                Clear("forgotten".into()),
                Forget("unavailable".into()),
                Detach("unavailable".into()),
                Handoff("unavailable".into()),
                Clear("unavailable".into()),
                Forget("pending".into()),
                Detach("pending".into()),
                Handoff("pending".into()),
                Forget("refused".into()),
                Detach("refused".into()),
                Handoff("refused".into()),
                Contain("refused".into(), "unconfirmed stop".into()),
            ])
            .collect::<Vec<_>>(),
    );

    assert_eq!(
        recover_unconfirmed_retirements(&port, &cursor).await,
        Err(OwnershipError::Stale)
    );
    assert_eq!(cursor.load(Ordering::Relaxed), 8);
    assert_eq!(
        port.events.into_inner().unwrap(),
        input()
            .chain([Forget("definitive".into())])
            .collect::<Vec<_>>(),
    );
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

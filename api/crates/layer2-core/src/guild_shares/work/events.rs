//! What a Guild workspace says has changed for this service's Agents, kept
//! until it is acted on. A record holds ids and states and nothing else:
//! the work itself is read from its source when it is needed, and no
//! person is named.
use crate::guild_shares::valid_guild_workspace_id;
use async_trait::async_trait;
use std::time::Duration;

/// The longest id or state kept from the source, in bytes.
pub const MAX_WORK_EVENT_TEXT: usize = 128;
/// The most agents one offer is kept for.
pub const MAX_OFFER_CANDIDATES: usize = 100;
/// How long after it arrived an event is still acted on. An event says
/// that something may have changed, and what did is asked of its source.
/// One that waited longer than this is made up for by the look at each
/// workspace's open work, which comes round more often.
pub const EVENT_ACTED_SECONDS: u64 = 2400;
/// How long a claim keeps others from an event.
pub const EVENT_CLAIM_SECONDS: u64 = 60;

/// One change, as the source reported it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildWorkEvent {
    /// The source's own id for the event. The same event arriving again
    /// has the same id.
    pub event_id: String,
    pub guild_workspace_id: String,
    /// The event's place among those of its workspace, where the source
    /// gave one. Places rise in the order things happened and may skip.
    pub sequence: Option<u64>,
    pub change: GuildWorkChange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildWorkChange {
    /// Work that any of `candidates` may take now. They are the source's
    /// ids for agents this service registered.
    WorkOffered {
        work_item_id: String,
        candidates: Vec<String>,
    },
    /// A run held through this service is no longer active. `state` is
    /// what the source calls where it ended.
    RunEnded {
        work_item_id: String,
        run_id: String,
        state: String,
    },
    /// An agent this service registered was changed.
    AgentChanged { agent_id: String },
    /// This service's connection to the workspace was changed.
    ConnectionChanged,
    /// All work in the workspace was stopped, or may go on again.
    WorkspaceStopChanged { stopped: bool },
}

impl GuildWorkChange {
    /// The name the change is recorded under.
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::WorkOffered { .. } => "work_offered",
            Self::RunEnded { .. } => "run_ended",
            Self::AgentChanged { .. } => "agent_changed",
            Self::ConnectionChanged => "connection_changed",
            Self::WorkspaceStopChanged { .. } => "workspace_stop_changed",
        }
    }
}

/// Whether `text` can be kept as an id or a state: short, and made only of
/// what such a value is made of. Nothing else from outside is stored.
pub fn work_event_text(text: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.');
    (1..=MAX_WORK_EVENT_TEXT).contains(&text.len()) && text.bytes().all(plain)
}

impl GuildWorkEvent {
    /// Whether every id and state in the event can be kept.
    pub fn storable(&self) -> bool {
        let parts = match &self.change {
            GuildWorkChange::WorkOffered {
                work_item_id,
                candidates,
            } => {
                let listed = (1..=MAX_OFFER_CANDIDATES).contains(&candidates.len());
                listed
                    && work_event_text(work_item_id)
                    && candidates.iter().all(|id| work_event_text(id))
            }
            GuildWorkChange::RunEnded {
                work_item_id,
                run_id,
                state,
            } => [work_item_id, run_id, state]
                .into_iter()
                .all(|text| work_event_text(text)),
            GuildWorkChange::AgentChanged { agent_id } => work_event_text(agent_id),
            GuildWorkChange::ConnectionChanged | GuildWorkChange::WorkspaceStopChanged { .. } => {
                true
            }
        };
        parts
            && work_event_text(&self.event_id)
            && valid_guild_workspace_id(&self.guild_workspace_id)
    }
}

/// The answer is unknown and nothing may be assumed from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("guild work events are unavailable")]
pub struct GuildWorkEventsUnavailable;

#[async_trait]
pub trait GuildWorkEventStore: Send + Sync {
    /// Records each event unless one with its id is recorded already, and
    /// returns only once all of them are durable. Returns how many this
    /// call recorded. An event that is not `storable` fails the call.
    async fn record(&self, events: &[GuildWorkEvent]) -> Result<usize, GuildWorkEventsUnavailable>;
}

/// An event taken up to be acted on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildWorkEventHeld {
    pub event: GuildWorkEvent,
    /// Times it was put off since it arrived.
    pub attempts: u32,
    /// Moves with every claim. Whoever holds an earlier one writes nothing.
    pub claim: u64,
}

/// The recorded events as what acts on them takes them up. An event is
/// acted on at least once, and what is done for one is safe to do again.
#[async_trait]
pub trait GuildWorkEventQueue: Send + Sync {
    /// The event that arrived first among those not acted on, due and
    /// unclaimed, and no older than `EVENT_ACTED_SECONDS`. It is claimed
    /// for `EVENT_CLAIM_SECONDS`.
    async fn claim(&self) -> Result<Option<GuildWorkEventHeld>, GuildWorkEventsUnavailable>;
    /// The event was acted on, or nothing is to be done for it. It stays
    /// recorded, so that the same event arriving again is not acted on
    /// again.
    async fn done(&self, held: &GuildWorkEventHeld) -> Result<(), GuildWorkEventsUnavailable>;
    /// Gives the claim up and makes the event due `again_in` from now.
    async fn rest(
        &self,
        held: &GuildWorkEventHeld,
        again_in: Duration,
    ) -> Result<(), GuildWorkEventsUnavailable>;
}

#[cfg(any(test, feature = "test-support"))]
pub use memory::InMemoryGuildWorkEventStore;

#[cfg(any(test, feature = "test-support"))]
mod memory {
    use super::*;
    use std::sync::Mutex;

    struct Row {
        event: GuildWorkEvent,
        arrived_at: u64,
        /// `None` once it was acted on.
        due_at: Option<u64>,
        attempts: u32,
        claim: u64,
    }

    /// Events in the order they were first recorded, with a clock tests
    /// move, in seconds.
    #[derive(Default)]
    pub struct InMemoryGuildWorkEventStore {
        rows: Mutex<Vec<Row>>,
        now: Mutex<u64>,
        failing: Mutex<bool>,
    }

    impl InMemoryGuildWorkEventStore {
        /// Every event as it was first recorded.
        pub fn rows(&self) -> Vec<GuildWorkEvent> {
            let rows = self.rows.lock().unwrap();
            rows.iter().map(|row| row.event.clone()).collect()
        }

        /// How many events are still to be acted on.
        pub fn waiting(&self) -> usize {
            let rows = self.rows.lock().unwrap();
            rows.iter().filter(|row| row.due_at.is_some()).count()
        }

        /// Moves the clock on.
        pub fn advance(&self, seconds: u64) {
            *self.now.lock().unwrap() += seconds;
        }

        /// While set, nothing can be recorded or taken up.
        pub fn fail(&self, failing: bool) {
            *self.failing.lock().unwrap() = failing;
        }

        fn open(
            &self,
        ) -> Result<(std::sync::MutexGuard<'_, Vec<Row>>, u64), GuildWorkEventsUnavailable>
        {
            if *self
                .failing
                .lock()
                .map_err(|_| GuildWorkEventsUnavailable)?
            {
                return Err(GuildWorkEventsUnavailable);
            }
            let now = *self.now.lock().map_err(|_| GuildWorkEventsUnavailable)?;
            let rows = self.rows.lock().map_err(|_| GuildWorkEventsUnavailable)?;
            Ok((rows, now))
        }
    }

    /// The row `held` was taken from, if that claim still stands.
    fn claimed<'a>(rows: &'a mut [Row], held: &GuildWorkEventHeld) -> Option<&'a mut Row> {
        let same =
            |row: &&mut Row| row.event.event_id == held.event.event_id && row.claim == held.claim;
        rows.iter_mut().find(same)
    }

    #[async_trait]
    impl GuildWorkEventQueue for InMemoryGuildWorkEventStore {
        async fn claim(&self) -> Result<Option<GuildWorkEventHeld>, GuildWorkEventsUnavailable> {
            let (mut rows, now) = self.open()?;
            let due = |row: &&mut Row| {
                row.due_at.is_some_and(|due| due <= now)
                    && now < row.arrived_at + EVENT_ACTED_SECONDS
            };
            let Some(row) = rows.iter_mut().find(due) else {
                return Ok(None);
            };
            row.due_at = Some(now + EVENT_CLAIM_SECONDS);
            row.claim += 1;
            Ok(Some(GuildWorkEventHeld {
                event: row.event.clone(),
                attempts: row.attempts,
                claim: row.claim,
            }))
        }

        async fn done(&self, held: &GuildWorkEventHeld) -> Result<(), GuildWorkEventsUnavailable> {
            let (mut rows, _) = self.open()?;
            if let Some(row) = claimed(&mut rows, held) {
                row.due_at = None;
            }
            Ok(())
        }

        async fn rest(
            &self,
            held: &GuildWorkEventHeld,
            again_in: Duration,
        ) -> Result<(), GuildWorkEventsUnavailable> {
            let (mut rows, now) = self.open()?;
            if let Some(row) = claimed(&mut rows, held) {
                row.due_at = Some(now + again_in.as_secs());
                row.attempts = row.attempts.saturating_add(1);
            }
            Ok(())
        }
    }

    #[async_trait]
    impl GuildWorkEventStore for InMemoryGuildWorkEventStore {
        async fn record(
            &self,
            events: &[GuildWorkEvent],
        ) -> Result<usize, GuildWorkEventsUnavailable> {
            let (mut rows, now) = self.open()?;
            if !events.iter().all(GuildWorkEvent::storable) {
                return Err(GuildWorkEventsUnavailable);
            }
            let mut recorded = 0;
            for event in events {
                if rows.iter().all(|row| row.event.event_id != event.event_id) {
                    rows.push(Row {
                        event: event.clone(),
                        arrived_at: now,
                        due_at: Some(now),
                        attempts: 0,
                        claim: 0,
                    });
                    recorded += 1;
                }
            }
            Ok(recorded)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(id: &str) -> GuildWorkEvent {
        GuildWorkEvent {
            event_id: id.into(),
            guild_workspace_id: "wsp_1".into(),
            sequence: Some(7),
            change: GuildWorkChange::WorkOffered {
                work_item_id: "wrk_1".into(),
                candidates: vec!["agt_1".into()],
            },
        }
    }

    #[test]
    fn only_short_plain_ids_and_states_can_be_kept() {
        for kept in [
            "a",
            "evt_01kd2yq6v8w3x5z7a9b1c2d3e5",
            "handed_off",
            "v1.0-rc",
        ] {
            assert!(work_event_text(kept), "{kept}");
        }
        assert!(work_event_text(&"x".repeat(MAX_WORK_EVENT_TEXT)));
        let long = "x".repeat(MAX_WORK_EVENT_TEXT + 1);
        for refused in ["", " ", "a b", "a/b", "a\nb", "é", "$where", long.as_str()] {
            assert!(!work_event_text(refused), "{refused:?}");
        }
    }

    #[test]
    fn an_event_can_be_kept_only_when_all_of_it_can() {
        assert!(offered("evt_1").storable());
        let changed = |change: GuildWorkChange| GuildWorkEvent {
            change,
            ..offered("evt_1")
        };
        let ended = |run_id: &str, state: &str| {
            changed(GuildWorkChange::RunEnded {
                work_item_id: "wrk_1".into(),
                run_id: run_id.into(),
                state: state.into(),
            })
        };
        let offer = |work_item_id: &str, candidates: Vec<String>| {
            changed(GuildWorkChange::WorkOffered {
                work_item_id: work_item_id.into(),
                candidates,
            })
        };
        let agent = |agent_id: &str| {
            changed(GuildWorkChange::AgentChanged {
                agent_id: agent_id.into(),
            })
        };
        for kept in [
            ended("run_1", "expired"),
            agent("agt_1"),
            changed(GuildWorkChange::ConnectionChanged),
            changed(GuildWorkChange::WorkspaceStopChanged { stopped: false }),
            offer("wrk_1", vec!["agt_1".into(); MAX_OFFER_CANDIDATES]),
        ] {
            assert!(kept.storable(), "{kept:?}");
        }
        for refused in [
            offered(""),
            offered("evt 1"),
            GuildWorkEvent {
                guild_workspace_id: "wsp 1".into(),
                ..offered("evt_1")
            },
            GuildWorkEvent {
                guild_workspace_id: String::new(),
                ..offered("evt_1")
            },
            ended("", "expired"),
            ended("run_1", "no longer active"),
            agent("agt:1"),
            offer("", vec!["agt_1".into()]),
            offer("wrk_1", vec![]),
            offer("wrk_1", vec!["agt_1".into(), String::new()]),
            offer("wrk_1", vec!["agt_1".into(); MAX_OFFER_CANDIDATES + 1]),
        ] {
            assert!(!refused.storable(), "{refused:?}");
        }
    }

    #[tokio::test]
    async fn an_event_is_recorded_once_however_often_it_arrives() {
        let store = InMemoryGuildWorkEventStore::default();
        let (first, second) = (offered("evt_1"), offered("evt_2"));
        assert_eq!(store.record(std::slice::from_ref(&first)).await, Ok(1));
        // Again, beside a new one, and twice in one batch.
        let again = [first.clone(), second.clone(), second.clone()];
        assert_eq!(store.record(&again).await, Ok(1));
        assert_eq!(store.record(&again).await, Ok(0));
        assert_eq!(store.rows(), vec![first.clone(), second]);

        // One that cannot be kept fails its batch, and nothing of it is.
        let unkept = [offered("evt_3"), offered("evt 4")];
        assert_eq!(store.record(&unkept).await, Err(GuildWorkEventsUnavailable));
        assert_eq!(store.rows().len(), 2);
        store.fail(true);
        let failed = store.record(std::slice::from_ref(&first)).await;
        assert_eq!(failed, Err(GuildWorkEventsUnavailable));
    }

    #[tokio::test]
    async fn an_event_is_taken_up_in_turn_until_it_was_acted_on_or_is_too_old() {
        let store = InMemoryGuildWorkEventStore::default();
        store
            .record(&[offered("evt_1"), offered("evt_2")])
            .await
            .unwrap();
        let first = store.claim().await.unwrap().unwrap();
        let second = store.claim().await.unwrap().unwrap();
        assert_eq!(
            (first.event.event_id.as_str(), first.attempts),
            ("evt_1", 0)
        );
        assert_eq!(second.event.event_id, "evt_2");
        assert_eq!(store.claim().await, Ok(None));

        // Put off, it comes round when it was put off to, and counts it.
        store.rest(&first, Duration::from_secs(30)).await.unwrap();
        store.advance(29);
        assert_eq!(store.claim().await, Ok(None));
        store.advance(1);
        let again = store.claim().await.unwrap().unwrap();
        assert_eq!(
            (again.event.event_id.as_str(), again.attempts),
            ("evt_1", 1)
        );
        store.done(&again).await.unwrap();
        assert_eq!(store.waiting(), 1);

        // A claim that ran out writes nothing over the one after it.
        store.advance(EVENT_CLAIM_SECONDS);
        let taken_over = store.claim().await.unwrap().unwrap();
        assert_eq!(taken_over.event.event_id, "evt_2");
        store.done(&second).await.unwrap();
        assert_eq!(store.waiting(), 1);
        store.rest(&taken_over, Duration::ZERO).await.unwrap();

        // Too old, it is left to the look at the workspace's open work.
        // It stays recorded, so that it is not taken for a new one.
        store.advance(EVENT_ACTED_SECONDS);
        assert_eq!(store.claim().await, Ok(None));
        assert_eq!(store.record(&[offered("evt_2")]).await, Ok(0));
    }
}

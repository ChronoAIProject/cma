//! A long reply records one delta per chunk and publishes that chunk's live
//! text after its record. Every read the stream awaits is slow, so a new chunk
//! arrives before the stream finishes one catch-up cycle.
use super::*;
use crate::observation_test_support::{custody, Facts};
use cma_conversation_service::agent_observation::{
            observation_scope, AgentObservationRefresh, AgentObservationService,
            AgentObservationStore, AgentObservationToken,
        };
use layer2_core::{
    resource_access::ResourceAccessSnapshot,
    sandbox::{
        store::SandboxStoreError,
        Agent, AgentReadError, AgentUpdateRecorder, DurableAgentUpdateRecorder,
    },
};
use std::sync::atomic::{AtomicBool, AtomicUsize};

const CHUNKS: usize = 300;
const CHUNK_INTERVAL: Duration = Duration::from_millis(50);
/// Each authority snapshot of the fallback poll and head wake modes.
const SNAPSHOT_DELAY_MS: usize = 20;
/// Each shared observation fact read. One worker serves the head hint, every
/// durable frame and every live frame in turn, so a chunk costs three reads.
const FENCE_DELAY: Duration = Duration::from_millis(14);
const MAX_CHUNKS_BEHIND: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wake {
    Poll,
    Head,
    Shared,
}

fn chunk(index: usize) -> String {
    format!("c{index:03} ")
}

struct SlowFacts(Arc<Facts>);

#[async_trait::async_trait]
impl AgentObservationStore for SlowFacts {
    fn ready(&self) -> bool {
        self.0.ready()
    }
    async fn source_generation(&self, agent: &Agent) -> Result<Option<Vec<u8>>, SandboxStoreError> {
        self.0.source_generation(agent).await
    }
    async fn fresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<Result<ResourceAccessSnapshot, AgentReadError>>, AgentReadError> {
        tokio::time::sleep(FENCE_DELAY).await;
        self.0.fresh(tokens).await
    }
    async fn refresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<AgentObservationRefresh>, AgentReadError> {
        tokio::time::sleep(FENCE_DELAY).await;
        self.0.refresh(tokens).await
    }
}

/// The production recorder with incremental text. Each chunk commits its
/// delta record, publishes the head hint, then publishes the live fragment
/// whose `after_seq` is that record's sequence.
fn incremental(f: &Fixture) -> Arc<dyn AgentUpdateRecorder> {
    DurableAgentUpdateRecorder::with_incremental_output_policy(
        f.store.clone(),
        Arc::default(),
        None,
        false,
        false,
        None,
        true,
    )
}

async fn say(
    updates: &Arc<dyn AgentUpdateRecorder>,
    id: &AgentId,
    generation: u64,
    assembly: &mut AgentMessageAssembly,
    message_id: &str,
    text: &str,
) {
    let update = serde_json::json!({
        "sessionUpdate": "agent_message_chunk", "messageId": message_id,
        "content": {"type": "text", "text": text}
    });
    updates
        .record_update(
            id,
            generation,
            assembly,
            &AgentRuntimeUpdate::Said(serde_json::from_value(update).unwrap()),
            "2026-12-11T00:00:00Z".into(),
        )
        .await
        .unwrap();
}

async fn paced(wake: Wake) -> (Following, Arc<dyn AgentUpdateRecorder>) {
    if wake != Wake::Shared {
        let (mut open, f, probe) = prepared(wake == Wake::Head).await;
        let updates = incremental(&f);
        open.watching = updates.subscribe_live(&open.header.id);
        if wake == Wake::Head {
            open.heads = updates.subscribe_head(&open.header.id);
        }
        open.state.updates = Some(updates.clone());
        probe.delay_ms.store(SNAPSHOT_DELAY_MS, Ordering::Relaxed);
        return (open, updates);
    }
    let f = fixture(true, true).await;
    let updates = incremental(&f);
    let id = AgentId("agt_fixture".into());
    let agent = f.store.get_agent(&id).await.unwrap().unwrap();
    // Commit the first output's prompt evidence before measuring, as `prepared` does.
    let generation = agent.conversation.runtime_generation.unwrap();
    let mut assembly = AgentMessageAssembly::default();
    say(&updates, &id, generation, &mut assembly, "ready", "ready").await;
    let facts = Arc::new(Facts {
        store: f.store.clone(),
        unavailable: AtomicBool::new(false),
        missing: AtomicBool::new(false),
    });
    let observation =
        AgentObservationService::new(f.state.reads.clone(), Arc::new(SlowFacts(facts)));
    observation.install_hints(updates.clone()).unwrap();
    let mut state = f.state.clone().with_updates(updates.clone());
    state.reads = f.state.reads.with_observation(observation);
    let auth = AuthenticatedResourceCaller {
        context: context("owner-a"),
        credential: None,
    };
    let opened = open(state, auth, id, None, HeaderMap::new());
    let mut open = observation_scope(custody(&agent), opened).await.unwrap();
    assert!(open.observation.is_some() && open.state.event_wake);
    open.pending.clear();
    open.initial_gap = false;
    (open, updates)
}

async fn live_text_keeps_pace(wake: Wake) {
    let (open, updates) = paced(wake).await;
    let id = open.header.id.clone();
    let generation = open.header.runtime_generation.unwrap();
    let produced = Arc::new(AtomicUsize::new(0));
    let producer = tokio::spawn({
        let produced = produced.clone();
        async move {
            let mut assembly = AgentMessageAssembly::default();
            for index in 0..CHUNKS {
                tokio::time::sleep(CHUNK_INTERVAL).await;
                let text = chunk(index);
                say(
                    &updates,
                    &id,
                    generation,
                    &mut assembly,
                    "long-reply",
                    &text,
                )
                .await;
                produced.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    let expected: String = (0..CHUNKS).map(chunk).collect();
    let mut body = response(open).into_body().into_data_stream();
    let (mut live, mut recorded, mut last_recorded) = (String::new(), 0_usize, 0_u64);
    let mut most_behind = 0;
    while live.len() < expected.len() {
        let Ok(Some(bytes)) = tokio::time::timeout(Duration::from_secs(5), body.next()).await
        else {
            break;
        };
        let wire = String::from_utf8(bytes.unwrap().to_vec()).unwrap();
        let line = |prefix: &str| {
            wire.lines()
                .find_map(|text| text.strip_prefix(prefix).map(str::to_owned))
        };
        // Keep-alive comments carry no event.
        let Some(event) = line("event: ") else {
            continue;
        };
        let data: serde_json::Value = serde_json::from_str(&line("data: ").unwrap()).unwrap();
        match event.as_str() {
            "cma.agent.event" => {
                recorded += 1;
                last_recorded = data["sequence"].as_u64().unwrap();
            }
            "cma.agent.live" if data["kind"] == "text_delta" => {
                // A live fragment never precedes its recorded predecessor.
                let after = data["after_sequence"].as_u64().unwrap();
                assert!(
                    after <= last_recorded,
                    "{wake:?}: {after} > {last_recorded}"
                );
                live.push_str(data["delta"].as_str().unwrap());
                assert!(
                    expected.starts_with(&live),
                    "{wake:?}: out of order: {live}"
                );
            }
            _ => panic!("{wake:?}: unexpected frame after {recorded} records: {wire}"),
        }
        let delivered = live.len() / chunk(0).len();
        let behind = produced.load(Ordering::SeqCst).saturating_sub(delivered);
        most_behind = most_behind.max(behind);
        assert!(
            behind <= MAX_CHUNKS_BEHIND,
            "{wake:?}: live text is {behind} chunks behind while {recorded} records arrived"
        );
    }
    assert_eq!(live, expected, "{wake:?}: every chunk arrives as live text");
    eprintln!("paced live text {wake:?}: at most {most_behind} chunks behind, {recorded} records");
    producer.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn first_live_fragment_of_a_new_turn_follows_its_recorded_predecessor() {
    use crate::responses::v2::controls::fixtures as controls;

    let f = fixture(false, true).await;
    let updates = incremental(&f);
    let probe = Probe::new(f.store.clone());
    let mut state = f.state.with_updates(updates.clone());
    state.reads = probe.reads();
    let id = AgentId("agt_fixture".into());
    let auth = AuthenticatedResourceCaller {
        context: context("owner-a"),
        credential: None,
    };
    let mut open = open(state, auth, id.clone(), None, HeaderMap::new())
        .await
        .unwrap();
    open.pending.clear();
    let idle_head = open.after;
    let generation = open.header.runtime_generation.unwrap();
    probe.delay_ms.store(SNAPSHOT_DELAY_MS, Ordering::Relaxed);
    let control = controls::Fixture {
        router: f.router,
        store: f.store,
        access: f.access,
    };

    // The poll reads the idle head, then awaits its closing authority check.
    // Start the queued Turn and publish its first chunk during that check.
    let poll = async {
        tokio::time::sleep(CHUNK_INTERVAL / 2).await;
        open.fill().await.unwrap();
    };
    let first_chunk = async {
        tokio::time::sleep(CHUNK_INTERVAL).await;
        controls::execute_next(&control).await;
        say(
            &updates,
            &id,
            generation,
            &mut AgentMessageAssembly::default(),
            "reply",
            "first chunk",
        )
        .await;
    };
    tokio::join!(poll, first_chunk);
    assert_eq!(open.after, idle_head);
    assert_eq!(open.header.active_turn, None);
    assert!(open.pending.is_empty());

    let agent = control.store.get_agent(&id).await.unwrap().unwrap();
    let turn = agent.conversation.active_turn.unwrap();
    let anchor = agent.conversation.last_seq;
    assert!(idle_head < turn && turn <= anchor);
    let mut body = response(open).into_body().into_data_stream();
    let data = |wire: &str| -> serde_json::Value {
        serde_json::from_str(
            wire.lines()
                .find_map(|line| line.strip_prefix("data: "))
                .unwrap(),
        )
        .unwrap()
    };
    for sequence in idle_head + 1..=anchor {
        let wire = next_wire(&mut body).await;
        assert!(wire.contains("event: cma.agent.event\n"), "{wire}");
        assert_eq!(data(&wire)["sequence"], sequence);
        if sequence == turn {
            assert!(wire.contains("\"turn_started\""), "{wire}");
        }
    }
    let live = tokio::time::timeout(Duration::from_secs(1), next_wire(&mut body))
        .await
        .expect("a fragment whose recorded predecessor has not been read yet is held and released after it, never dropped");
    assert!(live.contains("event: cma.agent.live\n"), "{live}");
    let fragment = data(&live);
    assert_eq!(fragment["turn_sequence"], turn);
    assert_eq!(fragment["after_sequence"], anchor);
    assert_eq!(fragment["delta"], "first chunk");
}

#[tokio::test(start_paused = true)]
async fn fallback_poll_streams_live_text_while_its_deltas_are_recorded() {
    live_text_keeps_pace(Wake::Poll).await;
}

#[tokio::test(start_paused = true)]
async fn head_wake_streams_live_text_while_its_deltas_are_recorded() {
    live_text_keeps_pace(Wake::Head).await;
}

#[tokio::test(start_paused = true)]
async fn shared_observation_streams_live_text_while_its_deltas_are_recorded() {
    live_text_keeps_pace(Wake::Shared).await;
}

//! Routing, refresh and release of read custody against a scripted database.
use super::{
    command_row_authority,
    mongo_peer::{found, Peer},
    observation_acquisition::{
        lease, member, observe_member_write, open, read_agent, read_member, reason, token, Source,
        Stage, CREATED, LEASES, MEMBERS, NEW, OLD,
    },
    retained_decisions,
};
use cma_core_store::{
    agent_commands::records,
    agent_observation_lease::{
        acquisition::AcquisitionSource,
        custody::{ObservationDestination, ObservationDestinationError},
        observer::{
            cohort::{fresh_snapshots, refresh, CohortSource},
            observed_commands, route_seen,
            routing::{resolve_destination, RoutingSource},
            rules::*,
            token_facts, Snapshots,
        },
        read,
    },
    CoreStore,
};
use layer2_core::{
    agent_ownership::{Member, Membership, OwnershipError},
    ids::{AgentId, AgentResponseId},
    resource_access::{ResourceAccessSnapshot, ResourceAccessStoreError, ResourceLineage},
    sandbox::{
        agent_io::{AgentCommand, AgentCommandPolicy as _},
        agent_observation::{
            AgentObservationAuthority, AgentObservationRefresh, AgentObservationToken,
            MAX_OBSERVATION_COHORT, MAX_PAGE_BYTES,
        },
        Agent, AgentReadError,
    },
    SandboxId,
};
use mongodb::bson::{doc, Bson, DateTime, Document};
use std::{
    sync::{atomic::AtomicUsize, Mutex},
    time::Duration,
};
use tokio::time::Instant;

const OWNERS: &str = "owners";
const COMMANDS: &str = "agent_commands";
const THIRD: &str = "third-member";
const OTHER_TIME: &str = "1970-01-01T00:00:02Z";

/// What the process knows, what its access reader answers and what the database holds.
struct World {
    /// Whether the process is a member at each question; the last answer stays.
    ready: Vec<bool>,
    /// The members at the time 1000; each serves until the time 9000.
    serving: Vec<&'static str>,
    native: Option<&'static str>,
    preferred: Option<usize>,
    agent: Option<Agent>,
    snapshots: fn(&[AgentId]) -> Snapshots,
    slow: Duration,
    stage: Stage,
    /// The stored custody that a routing read finds.
    stored: Option<Document>,
    extended: Option<Document>,
    /// The rows of a refresh or a release; `ROUND` stands for the round of this refresh.
    rows: Vec<Document>,
    moved: Vec<Document>,
    member: bool,
    commands: Vec<Document>,
}

const ROUND: &str = "this round";

impl Default for World {
    fn default() -> Self {
        let mut stage = Stage::with(None);
        stage.members = [NEW, THIRD].map(|name| member(name, true, false)).into();
        Self {
            ready: vec![true],
            serving: vec![NEW],
            native: None,
            preferred: Some(0),
            agent: Some(agent_at(CREATED)),
            snapshots: |ids| Ok(ids.iter().map(|id| Ok(snapshot(id, CREATED))).collect()),
            slow: Duration::ZERO,
            stage,
            stored: None,
            extended: None,
            rows: vec![],
            moved: vec![],
            member: true,
            commands: vec![],
        }
    }
}

struct Reader {
    source: Source,
    core: CoreStore,
    ready: Mutex<Vec<bool>>,
    serving: Vec<&'static str>,
    native: Option<&'static str>,
    agent: Option<Agent>,
    snapshots: fn(&[AgentId]) -> Snapshots,
    slow: Duration,
    asked: Mutex<Vec<Vec<String>>>,
}

fn agent_at(created_at: &str) -> Agent {
    let mut agent = retained_decisions::agent();
    agent.created_at = created_at.into();
    agent
}

fn snapshot(id: &AgentId, created_at: &str) -> ResourceAccessSnapshot {
    let mut agent = agent_at(created_at);
    agent.id = id.clone();
    ResourceAccessSnapshot {
        lineage: ResourceLineage {
            sandbox: retained_decisions::sandbox(),
            workspace: None,
            worktree: None,
            agent: Some(agent),
        },
        policy: None,
        shares: vec![],
    }
}

fn serving(name: &str) -> Member {
    Member {
        expires_at_ms: 9000,
        ..read_member(&member(name, true, false)).unwrap()
    }
}

impl World {
    async fn reader(self) -> Reader {
        let World {
            stage,
            stored,
            extended,
            rows,
            moved,
            member,
            commands,
            preferred,
            mut serving,
            ..
        } = self;
        // The placement of the test names the first member of the list.
        match preferred {
            Some(index) => serving.swap(0, index),
            None => serving.push("no placement"),
        }
        let (attempts, round) = (AtomicUsize::new(0), Mutex::new(String::new()));
        let peer = Peer::start(move |command| {
            let name = command.keys().next()?.as_str();
            match (name, command.get_str(name).unwrap_or_default()) {
                ("find", LEASES) if rows.is_empty() => {
                    found(command, stored.iter().cloned().collect())
                }
                ("find", LEASES) => found(command, rows.clone()),
                ("aggregate", LEASES) if !rows.is_empty() => {
                    let round = round.lock().unwrap().clone();
                    let mut rows = rows.clone();
                    for row in &mut rows {
                        if row.get_str("round").ok() == Some(ROUND) {
                            row.insert("round", &round);
                        }
                    }
                    found(command, rows)
                }
                ("findAndModify", LEASES)
                    if stored.is_some() && !command.contains_key("autocommit") =>
                {
                    let value = extended.clone().map(|mut extended| {
                        extended.insert("lease_write_time", DateTime::from_millis(1000));
                        extended
                    });
                    Some(doc! {"ok": 1, "value": value})
                }
                ("update", LEASES) => {
                    if let Some(claimed) = set_of(command).get("round") {
                        *round.lock().unwrap() = claimed.as_str().unwrap().into();
                    }
                    None
                }
                ("aggregate", OWNERS) => found(command, moved.clone()),
                ("find", MEMBERS) => {
                    let rows = if member {
                        vec![doc! {"_id": NEW}]
                    } else {
                        vec![]
                    };
                    found(command, rows)
                }
                ("find", COMMANDS) => found(command, commands.clone()),
                _ => stage.answer(&attempts, command),
            }
        })
        .await;
        Reader {
            core: peer.store(),
            source: Source::new(peer),
            ready: Mutex::new(self.ready),
            serving,
            native: self.native,
            agent: self.agent,
            snapshots: self.snapshots,
            slow: self.slow,
            asked: Mutex::default(),
        }
    }

    /// Route one read. The answer names the member, the epoch and whether it was selected again.
    async fn route(self, acquires: bool) -> Routed {
        let reader = self.reader().await;
        let id = AgentId("agt_fixture".into());
        let answer = resolve_destination(&reader.routing(), &id, CREATED, acquires).await;
        Routed {
            answer: answer
                .map(|to| {
                    (
                        to.member.instance_id,
                        to.authority.token.epoch,
                        to.reselected,
                    )
                })
                .map_err(reason),
            sent: names(&reader.source.peer.sent()),
            opened: reader.source.opened.into_inner().unwrap(),
        }
    }

    async fn refresh(self, tokens: &[AgentObservationToken]) -> Refreshed {
        let reader = self.reader().await;
        let started = Instant::now();
        let answer = refresh(&reader.cohort(), tokens).await;
        Refreshed {
            answer: answer.map_err(text),
            started,
            sent: reader.source.peer.sent(),
            asked: reader.asked.into_inner().unwrap(),
        }
    }

    async fn release(self, tokens: &[AgentObservationToken]) -> Released {
        let reader = self.reader().await;
        let answer = fresh_snapshots(&reader.cohort(), tokens).await;
        Released {
            answer: answer
                .map(|answers| answers.into_iter().map(outcome).collect())
                .map_err(text),
            sent: reader.source.peer.sent(),
            asked: reader.asked.into_inner().unwrap(),
        }
    }

    /// Read the commands of these responses. Each answer names the command.
    async fn read(self, ids: &[&str]) -> (Result<Vec<Option<String>>, String>, Vec<Document>) {
        let reader = self.reader().await;
        let ids: Vec<_> = ids.iter().map(|id| AgentResponseId((*id).into())).collect();
        let answer = observed_commands(&reader.core, reader.confirmed(), &ids)
            .await
            .map_err(text);
        let answer = answer.map(|answers| {
            let named = answers.into_iter().map(|answer| match answer {
                Ok(command) => {
                    assert!(!command.review_required);
                    let envelope = command.record.receipt.envelope;
                    Some(envelope.command_id.to_string())
                }
                Err(AgentReadError::NotFound) => None,
                Err(other) => panic!("another refusal: {other:?}"),
            });
            named.collect()
        });
        (answer, reader.source.peer.sent())
    }
}

struct Routed {
    answer: Result<(String, u64, bool), String>,
    sent: Vec<String>,
    opened: Vec<Vec<String>>,
}

impl Routed {
    fn serves(&self, member: &str, epoch: u64, reselected: bool) {
        assert_eq!(self.answer, Ok((member.to_owned(), epoch, reselected)));
    }

    fn refused(&self, text: &str) {
        assert_eq!(self.answer, Err(text.to_owned()));
    }

    fn acquired(&self) -> bool {
        !self.opened.is_empty()
    }
}

struct Refreshed {
    answer: Result<Vec<AgentObservationRefresh>, String>,
    started: Instant,
    sent: Vec<Document>,
    asked: Vec<Vec<String>>,
}

impl Refreshed {
    /// The milliseconds that each custody lasts, and what was read under it.
    fn answers(&self) -> Vec<(u64, Option<String>)> {
        let answers = self.answer.as_ref().unwrap().iter();
        let answers = answers.map(|answer| {
            let left = answer.until.saturating_duration_since(self.started);
            // The answer counts from a moment shortly after the start of the test.
            let left = left.as_millis() as u64;
            let seen = answer.snapshot.as_ref().map(|read| match read {
                Ok(read) => read.lineage.agent.as_ref().unwrap().id.to_string(),
                Err(error) => error.to_string(),
            });
            (left / 1000, seen)
        });
        answers.collect()
    }

    fn refused(&self, text: &str) {
        let refused = self.answer.as_ref().err().map(String::as_str);
        assert_eq!(refused, Some(format!("read observation: {text}").as_str()));
    }
}

struct Released {
    answer: Result<Vec<String>, String>,
    sent: Vec<Document>,
    asked: Vec<Vec<String>>,
}

fn outcome(answer: Result<ResourceAccessSnapshot, AgentReadError>) -> String {
    match answer {
        Ok(read) => read.lineage.agent.unwrap().id.to_string(),
        Err(AgentReadError::NotFound) => "not found".into(),
        Err(AgentReadError::Access(error)) => format!("access: {error}"),
        Err(other) => text(other),
    }
}

fn text(error: AgentReadError) -> String {
    match error {
        AgentReadError::Unavailable(text) => text,
        other => panic!("another refusal: {other:?}"),
    }
}

fn names(sent: &[Document]) -> Vec<String> {
    let named = |command: &Document| {
        let name = command.keys().next().unwrap();
        match command.get_str(name) {
            Ok(collection) => format!("{name} {collection}"),
            Err(_) => name.clone(),
        }
    };
    sent.iter().map(named).collect()
}

fn update_of(command: &Document) -> &Document {
    let updates = command.get_array("updates").unwrap();
    assert_eq!(updates.len(), 1);
    updates[0].as_document().unwrap()
}

/// The fields that an update by the server sets.
fn set_of(command: &Document) -> &Document {
    let stages = update_of(command).get_array("u").unwrap();
    assert_eq!(stages.len(), 1);
    stages[0]
        .as_document()
        .unwrap()
        .get_document("$set")
        .unwrap()
}

impl Reader {
    fn confirmed(&self) -> bool {
        let mut ready = self.ready.lock().unwrap();
        if ready.len() > 1 {
            ready.remove(0)
        } else {
            ready[0]
        }
    }

    fn cohort(&self) -> CohortSource<'_, Self> {
        CohortSource {
            store: self,
            core: &self.core,
            instance: NEW,
            protocol: 1,
            members: MEMBERS,
            owners: OWNERS,
            confirmed_member: Self::confirmed,
            snapshots: |reader, ids| {
                Box::pin(async move {
                    let asked = ids.iter().map(AgentId::to_string).collect();
                    reader.asked.lock().unwrap().push(asked);
                    tokio::time::sleep(reader.slow).await;
                    (reader.snapshots)(ids)
                })
            },
        }
    }

    fn routing(&self) -> RoutingSource<'_, Self> {
        RoutingSource {
            acquisition: AcquisitionSource {
                store: self,
                core: &self.core,
                members: MEMBERS,
                read_agent,
                read_member,
                membership: |reader| {
                    Box::pin(async move {
                        Ok(Membership {
                            now_ms: 1000,
                            members: reader.serving.iter().map(|name| serving(name)).collect(),
                        })
                    })
                },
                open: |reader, members, until| open(&reader.source, members, until),
                observe_member_write: |reader, operation, member, session, write| {
                    observe_member_write(&reader.source, operation, member, session, write)
                },
            },
            confirmed_member: Self::confirmed,
            native_owner: |reader, id| {
                assert_eq!(id.as_str(), "agt_fixture");
                Box::pin(async move { Ok(reader.native.map(str::to_owned)) })
            },
            agent: |reader, _| Box::pin(async move { Ok(reader.agent.clone()) }),
            preferred_member,
        }
    }
}

fn preferred_member<'a>(
    parent: &SandboxId,
    membership: &'a Membership,
) -> Result<Option<&'a Member>, OwnershipError> {
    assert_eq!(parent.as_str(), "sbx_lifecycle");
    let members = &membership.members;
    let placed = members
        .iter()
        .all(|member| member.instance_id != "no placement");
    Ok(members.first().filter(|_| placed))
}

/// The stored custody of this member with another end.
fn until(instance: &str, expires: i64) -> Document {
    let mut row = lease(instance, 3, true);
    row.insert("expires_at", DateTime::from_millis(expires));
    row
}

/// One row of a refresh: the custody of this Agent, claimed by this round.
fn row(agent: &str, round: &str, expires: i64) -> Document {
    let mut row = until(NEW, expires);
    row.insert("_id", agent);
    row.insert("round", round);
    row.insert("observed_at", DateTime::from_millis(1000));
    row
}

fn token_of(agent: &str) -> AgentObservationToken {
    AgentObservationToken {
        agent_id: AgentId(agent.into()),
        ..token(NEW, 3)
    }
}

fn tokens(agents: &[&str]) -> Vec<AgentObservationToken> {
    agents.iter().map(|agent| token_of(agent)).collect()
}

fn many(count: usize) -> Vec<AgentObservationToken> {
    (0..count)
        .map(|at| token_of(&format!("agt_{at}")))
        .collect()
}

fn command(id: &str, response: Option<&str>) -> Document {
    let mut command = command_row_authority::command();
    command.receipt.envelope.command_id.0 = id.into();
    command.receipt.response_id = response.map(|response| AgentResponseId(response.into()));
    if response.is_none() {
        // Only a message needs a response of its own.
        let interrupt = AgentCommand::Interrupt;
        command.receipt.envelope.request_fingerprint = interrupt.fingerprint().unwrap();
        command.receipt.envelope.command = interrupt;
    }
    records::document(&command).unwrap()
}

#[tokio::test]
async fn only_a_member_serves_a_cohort_within_its_limits() {
    assert_eq!(MAX_OBSERVATION_COHORT, 100);
    for (count, admitted) in [(0, false), (1, true), (100, true), (101, false)] {
        assert_eq!(cohort_admitted(true, count, 1, 100), admitted, "{count}");
        assert!(!cohort_admitted(false, count, 1, 100));
    }
    let away = || World {
        ready: vec![false],
        ..World::default()
    };
    let routed = away().route(true).await;
    routed.refused("member");
    assert!(routed.sent.is_empty());

    for (world, tokens) in [(away(), many(1)), (World::default(), many(101))] {
        let refreshed = world.refresh(&tokens).await;
        refreshed.refused("invalid observation cohort");
        assert!(refreshed.sent.is_empty());
    }
    for (world, tokens) in [(away(), many(1)), (World::default(), many(101))] {
        let released = world.release(&tokens).await;
        let refused = Err("read observation: invalid release cohort".to_owned());
        assert_eq!(released.answer, refused);
        assert!(released.sent.is_empty());
    }
    let refused = Err("read observation: invalid command cohort".to_owned());
    for (world, ids) in [
        (away(), vec!["response-1"]),
        (World::default(), vec![]),
        (World::default(), vec!["response-1"; 101]),
    ] {
        let (answer, sent) = world.read(&ids).await;
        assert_eq!(answer, refused);
        assert!(sent.is_empty());
    }
    // An empty cohort needs no read.
    let refreshed = World::default().refresh(&[]).await;
    assert!(refreshed.answers().is_empty() && refreshed.sent.is_empty());
    let released = World::default().release(&[]).await;
    assert_eq!(released.answer, Ok(vec![]));
    assert!(released.sent.is_empty());
}

#[tokio::test]
async fn a_retained_custody_is_read_in_its_order() {
    use RetainedCustody::*;
    for (stored, expires, expected) in [
        ("a", 1001, Live),
        ("a", 1000, Ended),
        ("a", 999, Ended),
        ("b", 1001, Other),
        ("b", 999, Other),
    ] {
        let custody = retained_custody(stored, "a", expires, 1000);
        assert_eq!(custody, expected, "{stored} {expires}");
    }
    for acquires in [false, true] {
        let live = World {
            stored: Some(until(NEW, 9000)),
            ..World::default()
        };
        let live = live.route(acquires).await;
        live.serves(NEW, 3, false);
        assert_eq!(live.sent, ["find agent_read_observers_v1"]);

        let mut other = until(NEW, 999);
        other.insert("created_at", OTHER_TIME);
        let other = World {
            stored: Some(other),
            ..World::default()
        };
        let other = other.route(acquires).await;
        other.refused("read observation: read custody incarnation changed");
        assert_eq!(other.sent, ["find agent_read_observers_v1"]);
    }
    let ended = || World {
        stored: Some(until(NEW, 1000)),
        ..World::default()
    };
    ended().route(false).await.refused("member");
    let acquired = ended().route(true).await;
    acquired.serves(NEW, 1, false);
    assert!(acquired.acquired());
}

#[tokio::test]
async fn only_an_acquiring_read_renews() {
    assert!(renews_first(true, true));
    assert!(!renews_first(true, false) && !renews_first(false, true));
    let near = || World {
        stored: Some(until(NEW, 5999)),
        extended: Some(until(NEW, 16_000)),
        ..World::default()
    };
    let renewed = near().route(true).await;
    renewed.serves(NEW, 3, false);
    assert_eq!(
        renewed.sent,
        [
            "find agent_read_observers_v1",
            "findAndModify agent_read_observers_v1"
        ]
    );
    let forwarded = near().route(false).await;
    forwarded.serves(NEW, 3, false);
    assert_eq!(forwarded.sent, ["find agent_read_observers_v1"]);

    // A custody that ended before its renewal is acquired like a missing one.
    let ended = World {
        extended: None,
        ..near()
    };
    let ended = ended.route(true).await;
    ended.serves(NEW, 1, false);
    assert!(ended.acquired());

    let left = World {
        ready: vec![true, false],
        ..near()
    };
    let left = left.route(true).await;
    left.refused("member");
    assert!(!left.acquired());
}

#[tokio::test]
async fn a_forwarded_read_never_acquires() {
    use RouteSeen::*;
    for (seen, acquiring) in [
        (NoLiveCustody, RouteStep::Acquire),
        (Served, RouteStep::Answer),
        (MemberMissing, RouteStep::Replace),
        (Refused, RouteStep::Answer),
    ] {
        assert_eq!(route_step(true, seen), acquiring, "{seen:?}");
        assert_eq!(route_step(false, seen), RouteStep::Answer, "{seen:?}");
    }
    let first = World::default().route(true).await;
    first.serves(NEW, 1, false);
    assert!(first.acquired());
    let absent = World::default().route(false).await;
    absent.refused("member");
    assert_eq!(absent.sent, ["find agent_read_observers_v1"]);

    // The live custody of a member that is gone is replaced by the acquiring read only.
    let gone = || {
        let mut world = World {
            stored: Some(until(OLD, 9000)),
            ..World::default()
        };
        world.stage.lease = Some(until(OLD, 9000));
        world
    };
    let replaced = gone().route(true).await;
    replaced.serves(NEW, 4, true);
    assert_eq!(replaced.opened, [[OLD, NEW]]);
    let forwarded = gone().route(false).await;
    forwarded.refused("member");
    assert_eq!(forwarded.sent, ["find agent_read_observers_v1"]);

    // A process that lost its membership during the acquisition does not answer.
    let left = World {
        ready: vec![true, false],
        ..World::default()
    };
    let left = left.route(true).await;
    left.refused("member");
    assert!(left.acquired());
}

#[tokio::test]
async fn the_native_owner_reads_before_the_preferred_member() {
    assert_eq!(reading_member(Some(1), Some(2)), Some(1));
    assert_eq!(reading_member(None, Some(2)), Some(2));
    assert_eq!(reading_member(None::<u8>, None), None);
    for (native, preferred, expected) in [
        (Some(THIRD), Some(0), Some(THIRD)),
        (None, Some(1), Some(THIRD)),
        (None, Some(0), Some(NEW)),
        // An owner that serves no reads is passed over.
        (Some(OLD), Some(0), Some(NEW)),
        (None, None, None),
        (Some(THIRD), None, Some(THIRD)),
    ] {
        let world = World {
            serving: vec![NEW, THIRD],
            native,
            preferred,
            ..World::default()
        };
        let reader = world.reader().await;
        let id = AgentId("agt_fixture".into());
        let answer = resolve_destination(&reader.routing(), &id, CREATED, true).await;
        let sent = reader.source.peer.sent();
        let asked = sent
            .iter()
            .find(|command| command.get_str("aggregate").ok() == Some(MEMBERS));
        let asked = asked.map(|command| {
            let first = command.get_array("pipeline").unwrap()[0].as_document();
            let wanted = first.unwrap().get_document("$match").unwrap();
            wanted.get_str("_id").unwrap()
        });
        assert_eq!(asked, expected, "{native:?} {preferred:?}");
        match expected {
            Some(expected) => assert_eq!(answer.unwrap().authority.token.instance_id, expected),
            None => assert_eq!(answer.err().map(reason).as_deref(), Some("member")),
        }
    }
}

#[tokio::test]
async fn an_agent_is_compared_with_its_creation() {
    assert!(same_incarnation(Some("a"), "a"));
    assert!(!same_incarnation(Some("b"), "a") && !same_incarnation(None, "a"));
    for agent in [None, Some(agent_at(OTHER_TIME))] {
        let routed = World {
            agent,
            ..World::default()
        };
        let routed = routed.route(true).await;
        routed.refused("read observation: read custody incarnation changed");
        assert!(!routed.acquired());
    }
    let released = World {
        rows: vec![
            row("agt_1", "7", 9000),
            row("agt_2", "7", 9000),
            row("agt_3", "7", 9000),
        ],
        snapshots: |ids| {
            Ok(vec![
                Ok(snapshot(&ids[0], CREATED)),
                Ok(snapshot(&ids[1], OTHER_TIME)),
                Ok(snapshot(&ids[2], OTHER_TIME)),
            ])
        },
        ..World::default()
    };
    let released = released
        .release(&tokens(&["agt_1", "agt_2", "agt_3"]))
        .await;
    let expected = ["agt_1", "not found", "not found"].map(str::to_owned);
    assert_eq!(released.answer, Ok(expected.into()));
}

#[test]
fn a_token_is_compared_in_every_field() {
    let token = AgentObservationToken {
        agent_id: AgentId("agent".into()),
        created_at: "created".into(),
        instance_id: "instance".into(),
        epoch: 7,
    };
    let facts = token_facts(&token);
    assert_eq!(
        (facts.agent, facts.created_at, facts.instance, facts.epoch),
        ("agent", "created", "instance", 7)
    );
    assert!(same_token(facts, facts));
    for changed in [
        TokenFacts {
            agent: "x",
            ..facts
        },
        TokenFacts {
            created_at: "x",
            ..facts
        },
        TokenFacts {
            instance: "x",
            ..facts
        },
        TokenFacts { epoch: 8, ..facts },
    ] {
        assert!(!same_token(changed, facts) && !same_token(facts, changed));
    }
}

#[test]
fn a_replaced_custody_is_reported() {
    let (old, new) = (token(OLD, 3), token(NEW, 4));
    let (old, new) = (token_facts(&old), token_facts(&new));
    assert!(!custody_reselected(None, new));
    assert!(!custody_reselected(Some(new), new));
    assert!(custody_reselected(Some(old), new));
}

#[tokio::test]
async fn a_peer_token_is_refused() {
    let (own, peer) = (token(NEW, 3), token(OLD, 3));
    let facts = |tokens: [&AgentObservationToken; 2]| {
        let tokens = tokens.map(token_facts);
        own_cohort(&tokens, NEW)
    };
    assert!(facts([&own, &own]) && own_cohort(&[], NEW));
    assert!(!facts([&own, &peer]) && !facts([&peer, &own]));
    let refreshed = World::default().refresh(&[own, peer]).await;
    refreshed.refused("observation belongs to a peer");
    assert!(refreshed.sent.is_empty());
}

#[test]
fn a_name_is_found_at_its_first_position() {
    let names = ["a", "b", "b"].map(str::to_owned);
    assert_eq!(listed_at(&names, "a"), Some(0));
    assert_eq!(listed_at(&names, "b"), Some(1));
    assert_eq!(listed_at(&names, "c"), None);
    assert_eq!(listed_at(&[], "a"), None);
}

#[tokio::test]
async fn a_refresh_reads_only_its_own_claim() {
    let held = token(NEW, 3);
    let facts = token_facts(&held);
    let stored = CustodyFacts {
        token: facts,
        round: "7",
        expires: 1001,
        now: 1000,
    };
    assert!(claimed_custody(Some(stored), facts, "7"));
    assert!(!claimed_custody(None, facts, "7"));
    assert!(!claimed_custody(Some(stored), facts, "8"));
    let ended = CustodyFacts {
        expires: 1000,
        ..stored
    };
    assert!(!claimed_custody(Some(ended), facts, "7"));
    let next = TokenFacts { epoch: 4, ..facts };
    assert!(!claimed_custody(Some(stored), next, "7"));

    let refreshed = World {
        rows: vec![row("agt_1", ROUND, 9000), row("agt_2", "0", 9000)],
        ..World::default()
    };
    let refreshed = refreshed
        .refresh(&tokens(&["agt_1", "agt_2", "agt_3"]))
        .await;
    assert_eq!(refreshed.asked, [["agt_1"]]);
    // A custody that this round claimed and that has ended is not read, so the cohort fails.
    let ended = World {
        rows: vec![row("agt_1", ROUND, 1000)],
        ..World::default()
    };
    let ended = ended.refresh(&tokens(&["agt_1"])).await;
    ended.refused("claimed snapshot absent");
}

#[tokio::test]
async fn every_asked_agent_is_answered() {
    assert!(complete_cohort(2, 2) && complete_cohort(0, 0));
    assert!(!complete_cohort(2, 1) && !complete_cohort(2, 3));
    let answers: [fn(&[AgentId]) -> Snapshots; 2] = [
        |_| Ok(vec![]),
        |ids| {
            Ok(vec![
                Ok(snapshot(&ids[0], CREATED)),
                Ok(snapshot(&ids[0], CREATED)),
            ])
        },
    ];
    for snapshots in answers {
        let refreshed = World {
            rows: vec![row("agt_1", ROUND, 9000)],
            snapshots,
            ..World::default()
        };
        let refreshed = refreshed.refresh(&tokens(&["agt_1"])).await;
        refreshed.refused("incomplete observation cohort");
    }
    let refused = World {
        rows: vec![row("agt_1", ROUND, 9000)],
        snapshots: |_| Err(ResourceAccessStoreError::Corrupt),
        ..World::default()
    };
    let refused = refused.refresh(&tokens(&["agt_1"])).await;
    refused.refused("resource authorization data is inconsistent");
}

#[tokio::test]
async fn only_answers_for_the_requested_agents_are_paired() {
    let held = tokens(&["agt_1", "agt_2"]);
    let answers: [(fn(&[AgentId]) -> Snapshots, &str); 4] = [
        (|_| Ok(vec![]), "incomplete observation cohort"),
        (
            |ids| {
                Ok(ids
                    .iter()
                    .chain(&ids[..1])
                    .map(|id| Ok(snapshot(id, CREATED)))
                    .collect())
            },
            "incomplete observation cohort",
        ),
        (
            |ids| {
                Ok(ids
                    .iter()
                    .rev()
                    .map(|id| Ok(snapshot(id, CREATED)))
                    .collect())
            },
            "observation snapshot does not name the requested Agent",
        ),
        (
            |ids| {
                let mut absent = snapshot(&ids[0], CREATED);
                absent.lineage.agent = None;
                Ok(vec![Ok(absent), Ok(snapshot(&ids[1], CREATED))])
            },
            "observation snapshot does not name the requested Agent",
        ),
    ];
    for (snapshots, expected) in answers {
        let world = || World {
            rows: vec![row("agt_1", ROUND, 9000), row("agt_2", ROUND, 9000)],
            snapshots,
            ..World::default()
        };
        world().refresh(&held).await.refused(expected);
        let released = world().release(&held).await;
        assert_eq!(
            released.answer,
            Err(format!("read observation: {expected}"))
        );
    }

    let repeated = tokens(&["agt_1", "agt_1"]);
    let world = || World {
        rows: vec![row("agt_1", ROUND, 9000)],
        ..World::default()
    };
    world()
        .refresh(&repeated)
        .await
        .refused("duplicate observation request");
    let released = world().release(&repeated).await;
    assert_eq!(
        released.answer,
        Err("read observation: duplicate observation request".into())
    );
}

#[tokio::test]
async fn a_refresh_answers_every_token() {
    let held = token(NEW, 3);
    let stored = CustodyFacts {
        token: token_facts(&held),
        round: "7",
        expires: 9000,
        now: 1000,
    };
    let ends = |expires, now| {
        Some(CustodyFacts {
            expires,
            now,
            ..stored
        })
    };
    use RefreshStep::*;
    for (custody, round, answered, expected) in [
        (None, "7", true, Expired),
        (Some(stored), "7", true, Read(8000)),
        (Some(stored), "7", false, Missing),
        (Some(stored), "8", false, Kept(8000)),
        (Some(stored), "8", true, Kept(8000)),
        (ends(1000, 1000), "8", false, Kept(0)),
        (ends(999, 1000), "7", true, Read(0)),
        (ends(i64::MAX, -1), "7", true, Read(i64::MAX as u64)),
        (ends(i64::MIN, i64::MAX), "7", true, Read(0)),
    ] {
        assert_eq!(refresh_step(custody, round, answered), expected);
    }

    let refreshed = World {
        rows: vec![
            row("agt_1", ROUND, 9000),
            row("agt_2", ROUND, 6000),
            row("agt_3", "0", 4000),
        ],
        snapshots: |ids| {
            Ok(vec![
                Ok(snapshot(&ids[0], CREATED)),
                Err(ResourceAccessStoreError::Conflict),
            ])
        },
        ..World::default()
    };
    let asked = tokens(&["agt_1", "agt_2", "agt_3", "agt_4"]);
    let refreshed = refreshed.refresh(&asked).await;
    assert_eq!(
        refreshed.answers(),
        [
            (8, Some("agt_1".to_owned())),
            (5, Some("resource authorization changed".to_owned())),
            (3, None),
            (0, None),
        ]
    );
    assert_eq!(refreshed.asked, [["agt_1", "agt_2"]]);
    let answered = refreshed.answer.unwrap().into_iter();
    assert_eq!(answered.map(|one| one.token).collect::<Vec<_>>(), asked);

    // The row and map ordering may differ from the order passed to the reader.
    let world = || World {
        rows: vec![row("agt_1", ROUND, 9000), row("agt_2", ROUND, 6000)],
        snapshots: |ids| {
            Ok(vec![
                Err(ResourceAccessStoreError::Conflict),
                Ok(snapshot(&ids[1], CREATED)),
            ])
        },
        ..World::default()
    };
    let asked = tokens(&["agt_2", "agt_1"]);
    let refreshed = world().refresh(&asked).await;
    assert_eq!(refreshed.asked, [["agt_2", "agt_1"]]);
    let denied = "resource authorization changed".to_owned();
    assert_eq!(
        refreshed.answers(),
        [(5, Some(denied.clone())), (8, Some("agt_1".to_owned()))]
    );
    let released = world().release(&asked).await;
    assert_eq!(released.asked, [["agt_2", "agt_1"]]);
    assert_eq!(
        released.answer,
        Ok(vec![format!("access: {denied}"), "agt_1".to_owned()])
    );

    // A process that is no member any more loses the whole cohort and writes nothing.
    let lost = World {
        rows: vec![row("agt_1", ROUND, 9000)],
        member: false,
        ..World::default()
    };
    let lost = lost.refresh(&tokens(&["agt_1", "agt_2"])).await;
    assert_eq!(lost.answers(), [(0, None), (0, None)]);
    assert_eq!(names(&lost.sent), ["find members"]);

    let left = World {
        rows: vec![row("agt_1", ROUND, 9000)],
        ready: vec![true, false],
        ..World::default()
    };
    let left = left.refresh(&tokens(&["agt_1"])).await;
    left.refused("member expired during observation");
    assert!(left.asked.is_empty());
}

#[tokio::test]
async fn a_refresh_claims_only_due_custody() {
    let refreshed = World {
        rows: vec![row("agt_1", ROUND, 9000)],
        ..World::default()
    };
    let refreshed = refreshed.refresh(&tokens(&["agt_1", "agt_2"])).await;
    let sent = &refreshed.sent;
    assert_eq!(
        names(sent),
        [
            "find members",
            "update agent_read_observers_v1",
            "aggregate agent_read_observers_v1",
            "aggregate owners"
        ]
    );
    let update = update_of(&sent[1]);
    assert!(update.get_bool("multi").unwrap());
    let round = set_of(&sent[1]).get_str("round").unwrap();
    assert_eq!(
        set_of(&sent[1]),
        &doc! {
            "expires_at": {"$add": ["$$NOW", 15_000_i64]},
            "next_refresh_at": {"$add": ["$$NOW", 1000_i64]}, "round": round,
        }
    );
    let filter = |agent: &str| {
        doc! {
            "_id": agent, "created_at": CREATED, "instance_id": NEW, "epoch": 3_i64,
            "document_schema_version": 1_i64,
        }
    };
    let filters = [filter("agt_1"), filter("agt_2")];
    let round: i64 = round.parse().unwrap();
    assert_eq!(
        update.get_document("q").unwrap(),
        &doc! {"$or": &filters[..], "$expr": {"$and": [
            {"$gt": ["$expires_at", "$$NOW"]}, {"$lte": ["$next_refresh_at", "$$NOW"]},
            {"$lt": [
                {"$convert": {"input": "$round", "to": "long", "onError": 0, "onNull": 0}},
                round,
            ]},
        ]}}
    );
    let stages = [
        doc! {"$match": {"$or": &filters[..]}},
        doc! {"$set": {"observed_at": "$$NOW"}},
    ];
    assert_eq!(
        sent[2].get_array("pipeline").unwrap(),
        &stages.map(Bson::Document).to_vec()
    );
}

#[tokio::test]
async fn refresh_never_uses_another_custody_of_the_same_agent() {
    let asked = tokens(&["agt_1"]);
    for (name, value) in [
        ("epoch", Bson::Int64(4)),
        ("instance_id", Bson::String(OLD.into())),
        ("created_at", Bson::String(OTHER_TIME.into())),
    ] {
        let mut other = row("agt_1", ROUND, 9000);
        other.insert(name, value);
        let result = World {
            rows: vec![other],
            ..World::default()
        }
        .refresh(&asked)
        .await;
        assert_eq!(result.answers(), [(0, None)]);
        assert_eq!(result.answer.unwrap()[0].token, asked[0]);
        assert!(!result.asked.iter().any(|agents| !agents.is_empty()));
    }
}

#[tokio::test]
async fn a_repeated_custody_is_refused() {
    let repeated = World {
        rows: vec![row("agt_1", ROUND, 9000), row("agt_1", "0", 9000)],
        ..World::default()
    };
    let repeated = repeated.refresh(&tokens(&["agt_1"])).await;
    repeated.refused("duplicate read custody");
    assert!(repeated.asked.is_empty());
    // A row has to be readable before it is compared.
    let mut unreadable = row("agt_1", ROUND, 9000);
    unreadable.insert("document_schema_version", 2_i64);
    let damaged = World {
        rows: vec![row("agt_1", ROUND, 9000), unreadable],
        ..World::default()
    };
    let damaged = damaged.refresh(&tokens(&["agt_1"])).await;
    damaged.refused("unsupported read custody version");
}

fn moved_owner(id: &str, member: &str, expires: i64) -> Document {
    doc! {
        "_id": id, "instance_id": member, "expires_at": DateTime::from_millis(expires),
        "observed_at": DateTime::from_millis(1500),
    }
}

#[tokio::test]
async fn a_moved_agent_leaves_its_reader() {
    let world = || World {
        rows: vec![row("agt_1", ROUND, 9000), row("agt_2", ROUND, 9000)],
        moved: vec![
            moved_owner("agt_2", OLD, 1501),
            moved_owner("agt_1", NEW, 1501),
            moved_owner("agt_1", OLD, 1500),
            moved_owner("foreign", OLD, 1501),
            doc! {"_id": "agt_1", "expires_at": DateTime::from_millis(1501), "observed_at": DateTime::from_millis(1500)},
        ],
        ..World::default()
    };
    let asked = tokens(&["agt_1", "agt_2"]);
    let refreshed = world().refresh(&asked).await;
    assert_eq!(
        refreshed.answers(),
        [(8, Some("agt_1".to_owned())), (0, None)]
    );
    assert_eq!(refreshed.asked, [["agt_1"]]);
    let released = world().release(&asked).await;
    assert_eq!(
        released.answer,
        Ok(vec![
            "agt_1".to_owned(),
            "read observation: read epoch changed".to_owned()
        ])
    );
    assert_eq!(released.asked, [["agt_1"]]);
    for sent in [refreshed.sent, released.sent] {
        let owners = sent
            .iter()
            .find(|command| command.get_str("aggregate").ok() == Some(OWNERS))
            .unwrap();
        let plan = owners.get_array("pipeline").unwrap();
        assert_eq!(
            plan[0]
                .as_document()
                .unwrap()
                .get_document("$match")
                .unwrap(),
            &doc! {
                "_id": {"$in": ["agt_1", "agt_2"]}, "instance_id": {"$ne": NEW},
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            }
        );
        assert_eq!(
            plan[1]
                .as_document()
                .unwrap()
                .get_document("$project")
                .unwrap(),
            &doc! {"_id": 1, "instance_id": 1, "expires_at": 1, "observed_at": "$$NOW"}
        );
        // Only the custody of the moved Agent ends.
        let ended = sent.last().unwrap();
        let query = update_of(ended).get_document("q").unwrap();
        let ended: Vec<_> = query
            .get_array("$or")
            .unwrap()
            .iter()
            .map(|one| one.as_document().unwrap().get_str("_id").unwrap())
            .collect();
        assert_eq!(ended, ["agt_2"]);
    }
}

#[tokio::test]
async fn only_held_custody_is_released() {
    let held = token(NEW, 3);
    let facts = token_facts(&held);
    assert!(custody_current(Some(facts), facts, NEW));
    assert!(!custody_current(Some(facts), facts, OLD));
    assert!(!custody_current(None, facts, NEW));
    let next = TokenFacts { epoch: 4, ..facts };
    assert!(!custody_current(Some(next), facts, NEW));

    let world = || World {
        rows: vec![
            row("agt_1", "7", 9000),
            row("agt_2", "7", 9000),
            row("agt_3", "7", 9000),
        ],
        ..World::default()
    };
    let mut asked = tokens(&["agt_1", "agt_2", "agt_3", "agt_4"]);
    asked[1].epoch = 4;
    asked[2].instance_id = OLD.into();
    let released = world().release(&asked).await;
    let changed = "read observation: read epoch changed";
    let expected = ["agt_1", changed, changed, changed].map(str::to_owned);
    assert_eq!(released.answer, Ok(expected.into()));
    assert_eq!(released.asked, [["agt_1"]]);
    let find = &released.sent[0];
    assert_eq!(
        find.get_document("filter").unwrap().get("$expr"),
        Some(&Bson::Document(doc! {"$gt": ["$expires_at", "$$NOW"]}))
    );

    let refused = World {
        snapshots: |_| Ok(vec![Err(ResourceAccessStoreError::NotFound)]),
        ..world()
    };
    let refused = refused.release(&tokens(&["agt_1"])).await;
    let expected = "access: resource not found".to_owned();
    assert_eq!(refused.answer, Ok(vec![expected]));

    let left = World {
        ready: vec![true, false],
        ..world()
    };
    let left = left.release(&tokens(&["agt_1"])).await;
    let expected = "read observation: member expired before release".to_owned();
    assert_eq!(left.answer, Err(expected));
}

#[tokio::test]
async fn a_page_of_commands_has_a_budget() {
    assert_eq!(bytes_within(3, 4, 7), Some(7));
    assert_eq!(bytes_within(3, 5, 7), None);
    assert_eq!(bytes_within(8, 0, 7), None);
    assert_eq!(bytes_within(1, usize::MAX, usize::MAX), None);

    let stored = || {
        vec![
            command("command-1", Some("response-1")),
            command("command-2", Some("response-2")),
        ]
    };
    let world = |commands| World {
        commands,
        ..World::default()
    };
    let (answer, sent) = world(stored())
        .read(&["response-2", "response-3", "response-1", "response-2"])
        .await;
    let expected = [
        Some("command-2"),
        None,
        Some("command-1"),
        Some("command-2"),
    ];
    assert_eq!(answer, Ok(expected.map(|id| id.map(str::to_owned)).into()));
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].get_document("filter").unwrap(),
        &doc! {"response_id": {"$in": ["response-2", "response-3", "response-1", "response-2"]}}
    );
    assert_eq!(sent[0].get_i64("limit").unwrap(), 5);

    let refused = |text: &str| Err(format!("read observation: {text}"));
    let mut twice = stored();
    twice.push(command("command-3", Some("response-1")));
    let (answer, _) = world(twice).read(&["response-1"]).await;
    assert_eq!(answer, refused("duplicate response command"));
    let (answer, _) = world(vec![command("command-1", None)])
        .read(&["response-1"])
        .await;
    assert_eq!(answer, refused("command response absent"));

    let mut large = stored();
    for row in &mut large {
        row.insert("padding", "x".repeat(MAX_PAGE_BYTES * 3 / 4));
    }
    let one = large[..1].to_vec();
    let (answer, _) = world(one).read(&["response-1"]).await;
    assert_eq!(answer, Ok(vec![Some("command-1".to_owned())]));
    let (answer, _) = world(large).read(&["response-1"]).await;
    assert_eq!(answer, refused("command observation byte budget"));
}

#[tokio::test]
async fn every_answer_of_a_retained_custody_has_its_name() {
    let served = ObservationDestination {
        member: serving(NEW),
        authority: AgentObservationAuthority::new(
            read(&lease(NEW, 3, true)).unwrap().token,
            Instant::now() + Duration::from_secs(1),
        ),
        reselected: false,
    };
    let refused = AgentReadError::Unavailable("text".into());
    for (routed, expected) in [
        (None, RouteSeen::NoLiveCustody),
        (Some(Ok(served)), RouteSeen::Served),
        (
            Some(Err(ObservationDestinationError::MemberUnavailable)),
            RouteSeen::MemberMissing,
        ),
        (
            Some(Err(ObservationDestinationError::Dependency(refused))),
            RouteSeen::Refused,
        ),
    ] {
        assert_eq!(route_seen(routed.as_ref()), expected);
    }
}

#[tokio::test]
async fn a_slow_refresh_is_refused() {
    let slow = World {
        rows: vec![row("agt_1", ROUND, 9000)],
        slow: Duration::from_secs(30),
        ..World::default()
    };
    let slow = slow.refresh(&tokens(&["agt_1"])).await;
    slow.refused("observation timed out");
    assert!(slow.started.elapsed() < Duration::from_secs(20));
    assert_eq!(slow.asked, [["agt_1"]]);
}

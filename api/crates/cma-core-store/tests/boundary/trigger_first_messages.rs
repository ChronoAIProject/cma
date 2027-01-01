//! The permanent binding of a first message: its row, and what proves it again.
use super::{
    adoption_store::refusal,
    agent_first_command::{self, asked, finds, human, peer, stored},
    mongo_peer::Peer,
    pending_adoption, retained_decisions,
};
use cma_core_store::{
    agent_admission::command_ids_at,
    agent_commands::records,
    sandbox_storage::agent_records::{agent_document, TRIGGER_BINDING_FIELD},
    trigger_first_messages::{
        bind_first_message, binding_document, indexes, launch_refusal, read_binding, replay,
        require_launch_binding, require_unbound, rules::LaunchRefusal, BindingRows, COLLECTION,
    },
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    ids::{AgentId, PublicTriggerId, SubjectId, TriggerId},
    resource_access::{ResourceActor, ResourceOwner, ResourcePolicyFence},
    sandbox::{
        agent_io::{AdmittedAgentCommand, TriggerFirstMessageBinding},
        store::{AgentAdmission, SandboxStoreError},
        Agent, AgentCreationOrigin, AgentCreationProvenance, AgentOrigin, AgentStatus, Sandbox,
    },
    trigger_domain::{
        Launch, LaunchAuthorityClass, LaunchFirstMessageCommand, LaunchInputProtocol,
        LaunchResolution, LaunchSeed, LaunchStoreError, LaunchTrustManifest, RequirementsSnapshot,
        ResolvedResource, ReviewRequirements,
    },
};
use mongodb::{
    bson::{deserialize_from_bson, doc, Bson, Document},
    Collection, Database,
};
use serde::de::DeserializeOwned;

const AT: &str = "2026-09-05T00:00:00Z";
const LAUNCHES: &str = "trigger_launches";
const INPUTS: &str = "trigger_launch_input_protocols";
const PROVENANCE: &str = "agent_creation_provenance";

pub(super) type StoredRows = Vec<(&'static str, Document)>;

/// The category of a refusal of the store.
pub(super) fn kind(error: SandboxStoreError) -> &'static str {
    match error {
        SandboxStoreError::NotFound => "missing",
        SandboxStoreError::Unavailable(_) => "unavailable",
        error => refusal(error.into()),
    }
}

/// One change of the row of this collection.
pub(super) fn changed(
    rows: &StoredRows,
    collection: &str,
    change: impl FnOnce(&mut Document),
) -> StoredRows {
    let mut rows = rows.clone();
    let row = rows.iter_mut().find(|(name, _)| *name == collection);
    change(&mut row.unwrap().1);
    rows
}

pub(super) fn without(rows: &StoredRows, collection: &str) -> StoredRows {
    let kept = rows.iter().filter(|(name, _)| *name != collection);
    kept.cloned().collect()
}

pub(super) fn person(subject: &str) -> ResourceOwner {
    ResourceOwner::Person {
        subject: SubjectId::new(subject),
    }
}

/// A Launch on the Sandbox and the Workspace of the fixture Agent.
pub(super) fn launch(with_protocol: bool) -> Launch {
    let agent = retained_decisions::agent();
    let mut launch = Launch::new(LaunchSeed {
        trigger_id: TriggerId("trg_fixture".into()),
        revision_digest: "a".repeat(64),
        public_id: PublicTriggerId("pub_fixture".into()),
        owner: agent.owner.clone(),
        authority: LaunchAuthorityClass::Visitor,
        placement_id: None,
        referrer_origin: None,
        requirements: RequirementsSnapshot {
            services: vec![],
            checked_at: AT.into(),
        },
        review: ReviewRequirements {
            needs: vec![],
            can_start_now: true,
        },
        trust: LaunchTrustManifest::none(),
        resolution: LaunchResolution::pending(),
        has_first_message: true,
        command_key_hash: "b".repeat(64),
        command_fingerprint: "c".repeat(64),
        created_at: AT.into(),
    })
    .unwrap();
    launch.resolution.sandbox = ResolvedResource::Reused(agent.sandbox_id);
    launch.resolution.workspace = ResolvedResource::Reused(agent.workspace_id);
    if with_protocol {
        let initiation = serde_json::json!({
            "schema_version": 1,
            "launch_id": launch.id.as_str(),
            "trigger_id": launch.trigger_id.as_str(),
            "owner": launch.owner.as_str(),
            "created_at": &launch.created_at,
            "command_fingerprint": &launch.command_fingerprint,
            "actor": {"kind": "human", "subject": launch.owner.as_str()},
        });
        launch.initiation = Some(serde_json::from_value(initiation).unwrap());
        launch.input_protocol = Some(LaunchInputProtocol::capture(&launch).unwrap());
    }
    launch
}

/// The request of this Launch, and its new Agent with a message without a command.
pub(super) fn launched_agent(launch: &Launch) -> (Agent, AgentAdmission) {
    let origin = AgentOrigin::Trigger {
        trigger_id: launch.trigger_id.as_str().into(),
        launch_id: launch.id.as_str().into(),
    };
    let actor = ResourceActor::Trigger {
        subject: launch.owner.clone(),
        launch_id: launch.id.clone(),
    };
    let admission = asked(origin, Some(actor));
    let mut agent = retained_decisions::agent();
    agent.origin = admission.origin.clone();
    agent.creation_fingerprint = admission.fingerprint().unwrap();
    let message = &mut agent.conversation.first_message;
    message.clone_from(&admission.first_message);
    (agent, admission)
}

/// A bound first message with everything that proves it.
#[derive(Clone)]
pub(super) struct Bound {
    pub(super) agent: Agent,
    pub(super) command: AdmittedAgentCommand,
    pub(super) launch: Option<Launch>,
}

impl Bound {
    pub(super) fn onboarding() -> Self {
        let (mut agent, _, command) = agent_first_command::onboarding();
        agent.status = AgentStatus::Ready;
        Self {
            agent,
            command,
            launch: None,
        }
    }

    /// The first message of a Launch. One with an input protocol names its binding itself.
    pub(super) fn launched(with_protocol: bool) -> Self {
        let mut launch = launch(with_protocol);
        let (mut agent, admission) = launched_agent(&launch);
        let parent: Sandbox = pending_adoption::sandbox();
        let policy = ResourcePolicyFence {
            sandbox_id: parent.id.clone(),
            sandbox_created_at: parent.created_at.clone(),
            policy_revision: 0,
        };
        let ids = command_ids_at("operation", 1, &agent);
        let prepared = TriggerFirstMessageBinding::prepare(
            &launch,
            &admission,
            &agent,
            &parent,
            policy,
            person("owner"),
            ids,
        );
        let (mut binding, request) = prepared.unwrap();
        let command = stored(&mut binding, request);
        if with_protocol {
            launch.input_binding_sha256 = Some(binding.digest().unwrap());
        }
        let message = agent.conversation.first_message.as_mut().unwrap();
        message.common_binding = Some(binding);
        Self {
            agent,
            command,
            launch: Some(launch),
        }
    }

    pub(super) fn every() -> [Self; 3] {
        [
            Self::onboarding(),
            Self::launched(false),
            Self::launched(true),
        ]
    }

    pub(super) fn binding(&self) -> &TriggerFirstMessageBinding {
        let message = self.agent.conversation.first_message.as_ref().unwrap();
        message.common_binding.as_ref().unwrap()
    }

    /// The same Agent before its message had a command.
    fn unbound(&self) -> Agent {
        let mut agent = self.agent.clone();
        let message = agent.conversation.first_message.as_mut().unwrap();
        message.common_binding = None;
        agent
    }

    /// The Agent, the binding, its command and its source.
    pub(super) fn rows(&self) -> StoredRows {
        let mut rows = vec![
            ("agents", agent_document(&self.agent).unwrap()),
            (COLLECTION, binding_document(self.binding()).unwrap()),
            ("agent_commands", records::document(&self.command).unwrap()),
        ];
        match &self.launch {
            Some(launch) => rows.extend(launch_rows(launch)),
            None => rows.push((PROVENANCE, created(&self.agent))),
        }
        rows
    }
}

/// The stored creation of an Agent by its owner.
fn created(agent: &Agent) -> Document {
    let parent = pending_adoption::sandbox();
    let record = AgentCreationProvenance {
        schema_version: 1,
        agent_id: agent.id.clone(),
        agent_created_at: agent.created_at.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        sandbox_created_at: parent.created_at,
        workspace_id: agent.workspace_id.clone(),
        worktree_id: agent.creation_worktree_id().clone(),
        owner: person("owner"),
        creation_origin: AgentCreationOrigin::Manual,
        created_by: Some(human("owner")),
        provisioning_origin: agent.origin.clone(),
        creation_fingerprint: agent.creation_fingerprint.clone(),
    };
    doc! {"_id": agent.id.as_str(), "record": record_bson(&record).unwrap()}
}

/// The Launch with the parts that stand beside its record, and the receipt of its input.
fn launch_rows(launch: &Launch) -> StoredRows {
    let id = launch.id.as_str();
    let mut row = doc! {"_id": id, "record": record_bson(launch).unwrap()};
    let Some(protocol) = &launch.input_protocol else {
        return vec![(LAUNCHES, row)];
    };
    row.insert("initiation", record_bson(&launch.initiation).unwrap());
    row.insert("trigger_input_protocol", record_bson(protocol).unwrap());
    let digest = launch.input_binding_sha256.as_deref();
    row.insert("trigger_input_binding_sha256", digest);
    vec![
        (LAUNCHES, row),
        (INPUTS, doc! {"_id": id, "binding_sha256": digest}),
    ]
}

fn part<T: DeserializeOwned>(row: &Document, name: &str) -> Option<T> {
    let part = row.get(name).filter(|part| **part != Bson::Null)?;
    deserialize_from_bson(part.clone()).ok()
}

fn read_launch(row: &Document) -> Result<Launch, LaunchStoreError> {
    let mut launch: Launch = part(row, "record").ok_or(LaunchStoreError::NotFound)?;
    launch.initiation = part(row, "initiation");
    launch.input_protocol = part(row, "trigger_input_protocol");
    launch.input_binding_sha256 = part(row, "trigger_input_binding_sha256");
    Ok(launch)
}

/// A Launch has the receipt of its input exactly when it has an input protocol.
fn require_input(launch: &Launch, row: Option<Document>) -> Result<(), LaunchStoreError> {
    match (launch.input_protocol.as_ref(), row) {
        (None, None) => Ok(()),
        (Some(_), Some(row))
            if row.get_str("_id").ok() == Some(launch.id.as_str())
                && row.get_str("binding_sha256").ok() == launch.input_binding_sha256.as_deref() =>
        {
            Ok(())
        }
        _ => Err(LaunchStoreError::NotFound),
    }
}

fn read_provenance(row: &Document) -> Result<AgentCreationProvenance, SandboxStoreError> {
    part(row, "record").ok_or_else(|| SandboxStoreError::Corrupt("creation fixture".into()))
}

/// The rows of a binding in the database of one peer.
pub(super) struct Store {
    pub(super) database: Database,
    commands: Collection<Document>,
    provenance: Collection<Document>,
}

impl Store {
    pub(super) fn new(peer: &Peer) -> Self {
        let database = peer.client.database("peer_fixture");
        Self {
            commands: database.collection("agent_commands"),
            provenance: database.collection(PROVENANCE),
            database,
        }
    }

    pub(super) fn rows(&self) -> BindingRows<'_> {
        BindingRows {
            database: &self.database,
            commands: &self.commands,
            provenance: &self.provenance,
            read_provenance,
            read_launch,
            require_input,
        }
    }
}

#[test]
fn an_agent_and_a_command_have_one_binding() {
    let indexes = indexes().map(|index| {
        let options = index.options.unwrap();
        (index.keys, options.name.unwrap(), options.unique)
    });
    let agent = doc! {"agent_id": 1_i32};
    let command = doc! {"command_id": 1_i32};
    assert_eq!(
        indexes,
        [
            (agent, "trigger_first_unique_agent".to_owned(), Some(true)),
            (
                command,
                "trigger_first_unique_command".to_owned(),
                Some(true)
            ),
        ]
    );
}

#[test]
fn a_binding_is_read_only_from_its_exact_row() {
    for bound in Bound::every() {
        let binding = bound.binding();
        let row = binding_document(binding).unwrap();
        let key = match &bound.launch {
            Some(launch) => launch.id.to_string(),
            None => "onboarding:agt_fixture".to_owned(),
        };
        assert_eq!(row.get_str("_id").unwrap(), key);
        assert_eq!(row.get_str("agent_id").unwrap(), "agt_fixture");
        let command = bound.command.receipt.envelope.command_id.as_str();
        assert_eq!(row.get_str("command_id").unwrap(), command);
        assert_eq!(read_binding(&row).as_ref(), Ok(binding));
        let other = |field: &str, value: Bson| {
            let mut row = row.clone();
            row.insert(field, value);
            read_binding(&row).map_err(kind)
        };
        for field in ["_id", "agent_id", "command_id", "extra"] {
            assert_eq!(other(field, "other".into()), Err("conflict"), "{field}");
        }
        assert_eq!(other("record", doc! {}.into()), Err("corrupt"));
        assert_eq!(
            other("document_schema_version", 99_i64.into()),
            Err("corrupt")
        );
    }
}

#[test]
fn an_agent_takes_back_only_its_own_binding() {
    for bound in Bound::every() {
        let row = doc! {TRIGGER_BINDING_FIELD: record_bson(bound.binding()).unwrap()};
        let mut agent = bound.unbound();
        assert_eq!(bind_first_message(&doc! {}, &mut agent), Ok(()));
        assert_eq!(agent, bound.unbound());
        assert_eq!(bind_first_message(&row, &mut agent), Ok(()));
        assert_eq!(agent, bound.agent);
        let mut other = bound.unbound();
        other.id = AgentId("agt_other".into());
        let mut silent = bound.unbound();
        silent.conversation.first_message = None;
        for mut agent in [other, silent] {
            let before = agent.clone();
            let refused = bind_first_message(&row, &mut agent);
            assert_eq!(refused.map_err(kind), Err("corrupt"));
            assert_eq!(agent, before);
        }
        let damaged = doc! {TRIGGER_BINDING_FIELD: "text"};
        let refused = bind_first_message(&damaged, &mut bound.unbound());
        assert_eq!(refused.map_err(kind), Err("corrupt"));
    }
}

#[tokio::test]
async fn only_an_agent_without_any_binding_is_from_before() {
    let bound = Bound::onboarding();
    let row = binding_document(bound.binding()).unwrap();
    for (rows, agent, expected) in [
        (vec![], bound.unbound(), Ok(())),
        (vec![], bound.agent.clone(), Err("conflict")),
        (
            vec![(COLLECTION, row.clone())],
            bound.unbound(),
            Err("conflict"),
        ),
        (
            vec![(COLLECTION, row)],
            bound.agent.clone(),
            Err("conflict"),
        ),
    ] {
        let peer = peer(rows).await;
        let answer = require_unbound(&Store::new(&peer).database, &agent).await;
        assert_eq!(answer.map_err(kind), expected);
        let sent = peer.sent();
        assert_eq!(finds(&sent), [COLLECTION]);
        let filter = sent[0].get_document("filter").unwrap();
        assert_eq!(filter, &doc! {"agent_id": "agt_fixture"});
    }
}

#[test]
fn a_launch_has_a_command_only_from_its_own_binding() {
    for with_protocol in [false, true] {
        let bound = Bound::launched(with_protocol);
        let launch = bound.launch.clone().unwrap();
        let row = binding_document(bound.binding()).unwrap();
        let receipt = &bound.command.receipt;
        let command = LaunchFirstMessageCommand {
            agent_id: receipt.envelope.agent_id.clone(),
            command_id: receipt.envelope.command_id.clone(),
            response_id: receipt.response_id.clone().unwrap(),
        };
        let own = require_launch_binding(&launch, Some(&row));
        assert_eq!(own, Ok(Some(command)));
        let missing = require_launch_binding(&launch, None);
        if with_protocol {
            assert_eq!(missing, Err(launch_refusal(LaunchRefusal::Missing)));
        } else {
            assert_eq!(missing, Ok(None));
        }
        let mut other = launch.clone();
        other.trigger_id = TriggerId("trg_other".into());
        let foreign = require_launch_binding(&other, Some(&row));
        assert_eq!(foreign.map_err(kind), Err("corrupt"));
    }
    // The receipt itself does not know the owner of the Launch.
    let bound = Bound::launched(false);
    let mut row = binding_document(bound.binding()).unwrap();
    let record = row.get_document_mut("record").unwrap();
    let receipt = record.get_document_mut("receipt").unwrap();
    let envelope = receipt.get_document_mut("envelope").unwrap();
    envelope.insert("owner", record_bson(&person("other")).unwrap());
    let foreign = require_launch_binding(bound.launch.as_ref().unwrap(), Some(&row));
    assert_eq!(foreign, Err(launch_refusal(LaunchRefusal::Owner)));
    for (refusal, text) in [
        (LaunchRefusal::Owner, "Trigger command owner differs"),
        (LaunchRefusal::Response, "Trigger command has no response"),
        (LaunchRefusal::Missing, "Launch command binding is missing"),
    ] {
        let stored = SandboxStoreError::Corrupt(text.into());
        assert_eq!(launch_refusal(refusal), stored);
    }
}

#[tokio::test]
async fn both_copies_of_a_binding_agree() {
    for bound in Bound::every() {
        let row = binding_document(bound.binding()).unwrap();
        let mut other = bound.agent.clone();
        other.created_at = "2026-09-04T00:00:00Z".into();
        let own = Ok(Some(bound.binding().clone()));
        for (stored, agent, expected) in [
            (true, bound.agent.clone(), own),
            (false, bound.unbound(), Ok(None)),
            (true, bound.unbound(), Err("corrupt")),
            (false, bound.agent.clone(), Err("corrupt")),
            // Both copies agree, but they name an earlier Agent of this identity.
            (true, other, Err("corrupt")),
        ] {
            for snapshot in [false, true] {
                let rows = stored.then(|| (COLLECTION, row.clone()));
                let peer = peer(rows.into_iter().collect()).await;
                let store = Store::new(&peer);
                let mut session = peer.client.start_session().await.unwrap();
                let read = replay::receipt(store.rows(), &agent, &mut session, snapshot).await;
                assert_eq!(read.map_err(kind), expected);
                let sent = peer.sent();
                assert_eq!(finds(&sent), [COLLECTION]);
                let filter = sent[0].get_document("filter").unwrap();
                assert_eq!(filter, &doc! {"agent_id": "agt_fixture"});
            }
        }
    }
}

/// The proof of the command of this Agent from these rows, and what was read for it.
async fn proved(
    agent: &Agent,
    rows: StoredRows,
    snapshot: bool,
) -> (Result<(), &'static str>, Vec<Document>) {
    let peer = peer(rows).await;
    let store = Store::new(&peer);
    let mut session = peer.client.start_session().await.unwrap();
    let proof = replay::require_command(store.rows(), agent, &mut session, snapshot).await;
    (proof.map_err(kind), peer.sent())
}

#[tokio::test]
async fn a_bound_message_is_proved_by_all_its_rows() {
    for bound in Bound::every() {
        let rows = bound.rows();
        let mut read = vec![COLLECTION, "agent_commands"];
        match &bound.launch {
            Some(_) => read.extend([LAUNCHES, INPUTS]),
            None => read.push(PROVENANCE),
        }
        for snapshot in [false, true] {
            let (proof, sent) = proved(&bound.agent, rows.clone(), snapshot).await;
            assert_eq!((proof, finds(&sent)), (Ok(()), read.clone()));
        }
        let source = read[2];
        for collection in ["agent_commands", source] {
            let (proof, _) = proved(&bound.agent, without(&rows, collection), false).await;
            assert_eq!(proof, Err("conflict"), "{collection}");
        }
        let mut other = bound.command.clone();
        other.receipt.agent_order = 2;
        let other = records::document(&other).unwrap();
        let rows = changed(&rows, "agent_commands", |row| *row = other);
        let (proof, sent) = proved(&bound.agent, rows, false).await;
        assert_eq!((proof, sent.len()), (Err("corrupt"), 2));
        // An Agent without a binding has nothing to prove.
        let (proof, sent) = proved(&bound.unbound(), vec![], false).await;
        assert_eq!((proof, finds(&sent)), (Ok(()), vec![COLLECTION]));
    }
    let bound = Bound::launched(true);
    let without_input = without(&bound.rows(), INPUTS);
    let damaged = changed(&bound.rows(), LAUNCHES, |row| {
        row.remove("record");
    });
    let foreign = changed(&bound.rows(), LAUNCHES, |row| {
        row.insert("trigger_input_binding_sha256", "f".repeat(64));
    });
    let wrong_input = changed(&bound.rows(), INPUTS, |row| {
        row.insert("binding_sha256", "f".repeat(64));
    });
    for snapshot in [false, true] {
        for (rows, read) in [
            (
                &without_input,
                vec![COLLECTION, "agent_commands", LAUNCHES, INPUTS],
            ),
            (&damaged, vec![COLLECTION, "agent_commands", LAUNCHES]),
            (&foreign, vec![COLLECTION, "agent_commands", LAUNCHES]),
            (
                &wrong_input,
                vec![COLLECTION, "agent_commands", LAUNCHES, INPUTS],
            ),
        ] {
            let (proof, sent) = proved(&bound.agent, rows.clone(), snapshot).await;
            assert_eq!((proof, finds(&sent)), (Err("corrupt"), read));
        }
    }
}

#[tokio::test]
async fn an_onboarding_is_proved_by_the_creation_of_its_agent() {
    let bound = Bound::onboarding();
    let rows = bound.rows();
    let other = |subject: &str| record_bson(&person(subject)).unwrap();
    let actor = |subject: &str| record_bson(&human(subject)).unwrap();
    let manual = record_bson(&AgentOrigin::Manual).unwrap();
    for (field, value, expected) in [
        ("agent_created_at", AT.into(), Ok(())),
        ("owner", other("owner"), Ok(())),
        ("created_by", actor("owner"), Ok(())),
        (
            "agent_created_at",
            "2026-09-04T00:00:00Z".into(),
            Err("conflict"),
        ),
        (
            "creation_fingerprint",
            "f".repeat(64).into(),
            Err("conflict"),
        ),
        ("provisioning_origin", manual, Err("conflict")),
        ("owner", other("other"), Err("conflict")),
        ("created_by", actor("other"), Err("conflict")),
        ("created_by", Bson::Null, Err("conflict")),
    ] {
        let rows = changed(&rows, PROVENANCE, |row| {
            row.get_document_mut("record").unwrap().insert(field, value);
        });
        let (proof, _) = proved(&bound.agent, rows, false).await;
        assert_eq!(proof, expected, "{field}");
    }
}

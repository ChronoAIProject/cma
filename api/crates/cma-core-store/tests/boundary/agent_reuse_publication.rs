//! The publication that the binding of a reused Agent names.
use super::{
    adoption_store::PeerLog,
    agent_admission::{first_message, request},
    agent_log_legacy_proof::agent_at,
    agent_log_segment_readback::published,
    mongo_peer::{found, Peer},
};
use cma_core_store::{
    agent_admission::{
        binding_id,
        reuse_publication::{message_change, require, rules::*},
    },
    agent_log_codec::log_document,
    agent_log_segments::{
        digest,
        publication::{identity, request_digest, Publication},
        TransactionLogError, FORMAT, HEADS, PUBLICATIONS,
    },
};
use cma_kit_mongo::record_bson;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery as Delivery;
use layer2_core::sandbox::{
    store::{AgentAdmission, SandboxStoreError},
    Agent, AgentLogEntry, AgentLogKind, FirstMessageDelivery,
};
use mongodb::bson::{doc, serialize_to_document, Bson, Document};

/// The time of the original request. A retry has a later one.
const ACCEPTED: &str = "2026-12-31T00:00:00Z";

fn queued(recovery_generation: u32) -> AgentLogKind {
    AgentLogKind::FirstMessageChanged {
        state: FirstMessageDelivery::Queued,
        recovery_generation,
    }
}

/// A reuse of an Agent, and everything that the database holds of it.
#[derive(Clone)]
struct Reuse {
    admission: AgentAdmission,
    agent: Agent,
    /// The log after the creation.
    entries: Vec<AgentLogKind>,
    receipt: Publication,
    stored: Publication,
}

impl Reuse {
    /// A reuse that wrote the last `written` of these entries.
    fn new(entries: Vec<AgentLogKind>, written: usize) -> Self {
        let mut admission = request();
        admission.first_message = Some(first_message("Reused fixture input."));
        let last = 1 + entries.len() as u64;
        let agent = agent_at(last);
        let (_, mut receipt) = published(&agent);
        receipt.publication_key = format!("reuse:{}", binding_id(&admission).unwrap());
        receipt.id = identity(
            agent.id.as_str(),
            &receipt.incarnation,
            &receipt.publication_key,
        );
        receipt.fingerprint = request_digest(&admission.fingerprint().unwrap()).unwrap();
        receipt.appended_at = ACCEPTED.into();
        receipt.last_seq = last as i64;
        receipt.expected_seq = receipt.last_seq - written as i64;
        receipt.first_seq = receipt.expected_seq + 1;
        Self {
            admission,
            agent,
            entries,
            stored: receipt.clone(),
            receipt,
        }
    }

    fn log(&self) -> Vec<Document> {
        let created = AgentLogKind::Created {
            workspace_id: self.agent.workspace_id.clone(),
            worktree_id: self.agent.creation_worktree_id().clone(),
        };
        let kinds = std::iter::once(&created).chain(&self.entries);
        let rows = kinds.zip(1..).map(|(kind, seq)| {
            log_document(&AgentLogEntry {
                agent_id: self.agent.id.clone(),
                seq,
                appended_at: ACCEPTED.into(),
                kind: kind.clone(),
            })
            .unwrap()
        });
        rows.collect()
    }

    fn row(&self) -> Document {
        doc! {
            "_id": self.agent.id.as_str(), "record": record_bson(&self.agent).unwrap(),
            "document_schema_version": 2_i64, "agent_log_format": FORMAT,
            "agent_log_incarnation": digest::incarnation(&self.agent),
            "agent_log_head_revision": 8_i64,
        }
    }

    /// The answer to this binding, and the collections that were read for it.
    async fn check(&self, binding: &Document) -> (Result<(), &'static str>, Vec<String>) {
        let log = self.log();
        let (mut head, _) = published(&self.agent);
        head.active_bytes = log
            .iter()
            .map(|row| mongodb::bson::serialize_to_vec(row).unwrap().len() as i64)
            .sum();
        head.lifetime_bytes = head.active_bytes;
        let head = serialize_to_document(&head).unwrap();
        let publication = serialize_to_document(&self.stored).unwrap();
        let agent = self.row();
        let peer = Peer::start(move |command| {
            let filter = command.get_document("filter").ok()?;
            let rows = match command.get_str("find").ok()? {
                "agents" => vec![agent.clone()],
                HEADS => vec![head.clone()],
                PUBLICATIONS if filter.get("_id") == publication.get("_id") => {
                    vec![publication.clone()]
                }
                // The rows of a range, else the creation. No row lies outside of the log.
                "agent_log" if filter.contains_key("seq") => log.clone(),
                "agent_log" if filter.get("_id") == log[0].get("_id") => vec![log[0].clone()],
                _ => Vec::new(),
            };
            found(command, rows)
        })
        .await;
        let store = PeerLog::new(&peer);
        let mut session = peer.client.start_session().await.unwrap();
        let answer = require(
            store.logs(),
            &self.admission,
            &self.agent,
            &self.row(),
            binding,
            &mut session,
            false,
        )
        .await;
        let answer = answer.map_err(|error| match error {
            TransactionLogError::Driver(error) => panic!("{error}"),
            TransactionLogError::Domain(SandboxStoreError::Conflict) => "conflict",
            TransactionLogError::Domain(SandboxStoreError::Corrupt(_)) => "corrupt",
            TransactionLogError::Domain(error) => panic!("{error}"),
        });
        let sent = peer.sent().into_iter();
        let read = sent.filter_map(|command| command.get_str("find").ok().map(str::to_owned));
        (answer, read.collect())
    }

    async fn answer(&self) -> Result<(), &'static str> {
        let publication = serialize_to_document(&self.receipt).unwrap();
        self.check(&doc! {"log_publication": publication}).await.0
    }
}

#[tokio::test]
async fn a_reuse_names_at_most_one_entry() {
    assert_eq!(Reuse::new(vec![queued(0)], 1).answer().await, Ok(()));
    // A reuse without a new first message wrote no entry.
    assert_eq!(Reuse::new(vec![queued(1)], 0).answer().await, Ok(()));
    let two = Reuse::new(vec![queued(0), queued(0)], 2);
    let publication = serialize_to_document(&two.receipt).unwrap();
    let (answer, read) = two.check(&doc! {"log_publication": publication}).await;
    assert_eq!((answer, read.len()), (Err("conflict"), 0));

    let reuse = Reuse::new(vec![queued(0)], 1);
    // A binding from before the segments names no publication.
    let (answer, read) = reuse.check(&doc! {"_id": "binding"}).await;
    assert_eq!((answer, read.len()), (Ok(()), 0));
    for (binding, refused) in [
        (Bson::Null, "conflict"),
        ("text".into(), "conflict"),
        (doc! {}.into(), "corrupt"),
    ] {
        let (answer, read) = reuse.check(&doc! {"log_publication": binding}).await;
        assert_eq!((answer, read.len()), (Err(refused), 0));
    }
    // Another request does not own this publication.
    let mut other = reuse.clone();
    other.admission.title = Some("Changed title".into());
    assert_eq!(other.answer().await, Err("conflict"));
    let mut other = reuse.clone();
    other.admission.creation_key.push_str("-other");
    assert_eq!(other.answer().await, Err("conflict"));
    // The binding and the stored publication must be the same.
    let mut changed = reuse.clone();
    changed.stored.result_digest = digest::binary([6; 32]);
    assert_eq!(changed.answer().await, Err("corrupt"));
    let mut lost = reuse;
    lost.stored.id = "other".into();
    assert_eq!(lost.answer().await, Err("corrupt"));

    assert!(reuse_entries_fit(1, 1) && reuse_entries_fit(1, 2) && !reuse_entries_fit(1, 3));
    assert!(!reuse_entries_fit(i64::MIN, i64::MAX));
}

#[tokio::test]
async fn only_the_queued_first_message_is_a_reuse() {
    let change = |state, recovery| Some(MessageChange { state, recovery });
    assert_eq!(message_change(&queued(3)), change(Delivery::Queued, 3));
    let answer = AgentLogKind::AgentMessage {
        content: "answer".into(),
    };
    assert_eq!(message_change(&answer), None);
    for (name, event) in super::agent_log_events::every_event() {
        let changes = name == "FirstMessageChanged";
        assert_eq!(message_change(&event).is_some(), changes, "{name}");
    }
    let mut others = vec![queued(1), answer];
    for state in [
        FirstMessageDelivery::DispatchFenced,
        FirstMessageDelivery::WriteConfirmed,
        FirstMessageDelivery::ExecutionObserved,
        FirstMessageDelivery::Completed,
        FirstMessageDelivery::Failed,
        FirstMessageDelivery::RecoveryRequired,
    ] {
        others.push(AgentLogKind::FirstMessageChanged {
            state,
            recovery_generation: 0,
        });
    }
    assert!(entry_queues_message(message_change(&queued(0))));
    for other in others {
        assert!(!entry_queues_message(message_change(&other)));
        // The entry before the reuse may be any other one.
        let before = Reuse::new(vec![other.clone(), queued(0)], 1);
        assert_eq!(before.answer().await, Ok(()));
        let refused = Reuse::new(vec![other], 1);
        assert_eq!(refused.answer().await, Err("conflict"));
    }
}

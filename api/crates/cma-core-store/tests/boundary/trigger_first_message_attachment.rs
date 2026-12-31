//! A first message gets one command, and both name each other for good.
use super::{
    admission_records::Rows,
    adoption_store::refusal,
    adoption_witness::starting,
    agent_first_command::{self, finds, lease, read_policy},
    agent_log_legacy_proof::agent_at,
    agent_reuse_history::statement,
    command_row_authority,
    mongo_peer::Peer,
    pending_adoption,
    trigger_first_messages::{launch, launched_agent, Bound, Store, StoredRows},
};
use cma_core_store::{
    agent_admission::{command_ids_at, first_command::ReservationWork},
    agent_admission_errors::ApplyError,
    create_rollback::startup_operation_id,
    sandbox_storage::agent_records::TRIGGER_BINDING_FIELD,
    trigger_first_messages::{
        attachment::{attach, new_command, rules::*, AttachmentWork},
        binding_document, COLLECTION,
    },
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    admission::AdmissionCause,
    sandbox::{
        agent_io::{CommandReservation, CommandReservationResult, TriggerFirstMessageBinding},
        store::{AgentAdmission, SandboxStoreError},
        Agent, AgentStatus, Sandbox,
    },
    trigger_domain::Launch,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use std::sync::Mutex;

const LAUNCHES: &str = "trigger_launches";

/// The application's reservations, which keep what they were asked for.
struct Reservations {
    /// The end of the log when the command is stored.
    cursor: u64,
    exists: bool,
    asked: Mutex<Vec<(&'static str, CommandReservation, AdmissionCause)>>,
}

impl Reservations {
    fn reserve(
        &self,
        how: &'static str,
        request: &CommandReservation,
        cause: AdmissionCause,
    ) -> CommandReservationResult {
        let asked = (how, request.clone(), cause);
        self.asked.lock().unwrap().push(asked);
        let command = Box::new(request.record(1, self.cursor, None).unwrap());
        if self.exists {
            CommandReservationResult::Existing(command)
        } else {
            CommandReservationResult::Created(command)
        }
    }
}

fn read_sandbox(_: &Document) -> Result<Sandbox, SandboxStoreError> {
    Ok(pending_adoption::sandbox())
}

/// One admission of a first message. A test changes one part of it.
struct Admission {
    agent: Agent,
    admission: AgentAdmission,
    launch: Option<Launch>,
    rows: StoredRows,
    /// An earlier command holds the key of this one.
    exists: bool,
    /// The collection whose update matches no row.
    moved: Option<&'static str>,
}

/// What an admission has answered, asked for and sent.
struct Attached {
    answer: Result<(), &'static str>,
    agent: Agent,
    asked: Vec<(&'static str, CommandReservation, AdmissionCause)>,
    sent: Vec<Document>,
}

impl Attached {
    fn binding(&self) -> Option<&TriggerFirstMessageBinding> {
        let message = self.agent.conversation.first_message.as_ref()?;
        message.common_binding.as_ref()
    }

    /// The inserts and updates with their collections.
    fn written(&self) -> Vec<&str> {
        let names = self.sent.iter().filter_map(|command| {
            let insert = command.get_str("insert");
            insert.or(command.get_str("update")).ok()
        });
        names.collect()
    }
}

impl Admission {
    /// The onboarding of an Agent whose startup is open under fence 3.
    fn onboarding(status: AgentStatus) -> Self {
        let (mut agent, admission, _) = agent_first_command::onboarding();
        agent.status = status;
        let message = agent.conversation.first_message.as_mut().unwrap();
        message.common_binding = None;
        let mut rows = parents();
        if status == AgentStatus::Starting {
            let row = doc! {
                "_id": agent.id.as_str(), "status": "starting", "op_lease": lease("start_agent", 3),
            };
            rows.push(("agents", row));
        }
        Self {
            agent,
            admission,
            launch: None,
            rows,
            exists: false,
            moved: None,
        }
    }

    fn launched(with_protocol: bool) -> Self {
        let launch = launch(with_protocol);
        let (agent, admission) = launched_agent(&launch);
        Self {
            agent,
            admission,
            launch: Some(launch),
            rows: parents(),
            exists: false,
            moved: None,
        }
    }

    async fn attach(&self, startup: Option<u64>) -> Attached {
        let (rows, moved) = (Rows(self.rows.clone()), self.moved);
        let peer = Peer::start(move |command| match command.get_str("update") {
            Ok(collection) if Some(collection) == moved => {
                Some(doc! {"ok": 1, "n": 0_i32, "nModified": 0_i32})
            }
            _ => rows.answer(command),
        })
        .await;
        let binding = Store::new(&peer);
        let rows = |name: &str| -> Collection<Document> { binding.database.collection(name) };
        let (agents, policies) = (rows("agents"), rows("resource_policies"));
        let sandboxes = rows("sandboxes");
        let store = Reservations {
            cursor: self.agent.conversation.last_seq,
            exists: self.exists,
            asked: Mutex::default(),
        };
        let work = AttachmentWork {
            reservation: ReservationWork {
                store: &store,
                agents: &agents,
                policies: &policies,
                read_policy,
                reserve_startup: |store: &Reservations, request, cause, _| {
                    let answer = store.reserve("startup", request, cause);
                    Box::pin(async move { Ok(answer) })
                },
                reserve: |store: &Reservations, request, cause, _| {
                    let answer = store.reserve("now", request, cause);
                    Box::pin(async move { Ok(answer) })
                },
            },
            binding: binding.rows(),
            sandboxes: &sandboxes,
            read_sandbox,
        };
        let mut agent = self.agent.clone();
        let mut session = peer.client.start_session().await.unwrap();
        let launch = self.launch.as_ref();
        let answer = attach(
            work,
            launch,
            &self.admission,
            &mut agent,
            startup,
            &mut session,
        );
        let answer = answer.await.map_err(refusal);
        Attached {
            answer,
            agent,
            asked: store.asked.into_inner().unwrap(),
            sent: peer.sent(),
        }
    }
}

fn parents() -> StoredRows {
    let sandbox = pending_adoption::sandbox();
    vec![("sandboxes", doc! {"_id": sandbox.id.as_str()})]
}

#[tokio::test]
async fn an_onboarding_message_is_bound_in_one_order() {
    let request = Admission::onboarding(AgentStatus::Ready).admission;
    let own = startup_operation_id(&request.origin, &request.owner, &request.creation_key);
    for (status, startup, how, operation, fence) in [
        (AgentStatus::Starting, Some(3), "startup", "operation", 3),
        (AgentStatus::Ready, None, "now", own.as_str(), 1),
    ] {
        let admission = Admission::onboarding(status);
        let attached = admission.attach(startup).await;
        assert_eq!(attached.answer, Ok(()));
        let [(reservation, request, cause)] = &attached.asked[..] else {
            panic!("one reservation");
        };
        assert_eq!((*reservation, *cause), (how, AdmissionCause::Continuation));
        let ids = command_ids_at(operation, fence, &admission.agent);
        assert_eq!(request.envelope.command_id, ids.0);
        assert_eq!(request.response_id, Some(ids.1));
        assert_eq!(request.policy.policy_revision, 0);

        let mut read = vec!["sandboxes", "resource_policies"];
        read.extend(startup.map(|_| "agents"));
        assert_eq!(finds(&attached.sent), read);
        assert_eq!(attached.written(), [COLLECTION, "agents"]);
        let binding = attached.binding().unwrap();
        let bound = &binding.receipt().envelope.command_id;
        assert_eq!(bound, &request.envelope.command_id);
        let [.., insert, update] = &attached.sent[..] else {
            panic!("two writes");
        };
        let rows = insert.get_array("documents").unwrap();
        let stored = binding_document(binding).unwrap();
        assert_eq!(rows[..], [stored.into()]);
        let (filter, update) = statement(update);
        assert_eq!(filter.get_str("_id").unwrap(), "agt_fixture");
        let named = doc! {TRIGGER_BINDING_FIELD: record_bson(binding).unwrap()};
        assert_eq!(update, doc! {"$set": named});
        if startup.is_none() {
            let unnamed = doc! {
                "_id": "agt_fixture",
                "revision": admission.agent.revision as i64,
                TRIGGER_BINDING_FIELD: {"$exists": false},
            };
            assert_eq!(filter, unnamed);
        }
        // Another change of the Agent refuses the whole admission.
        let moved = Admission {
            moved: Some("agents"),
            ..admission
        };
        let moved = moved.attach(startup).await;
        assert_eq!(moved.answer, Err("conflict"));
        assert!(moved.binding().is_none());
    }
    // The policy names another owner, and this message speaks only for the owner of the Agent.
    let mut owned = Admission::onboarding(AgentStatus::Ready);
    let policy = doc! {"_id": pending_adoption::sandbox().id.as_str(), "revision": 7_i64};
    owned.rows.push(("resource_policies", policy));
    let refused = owned.attach(None).await;
    assert_eq!(refused.answer, Err("corrupt"));
    assert!(refused.asked.is_empty() && refused.written().is_empty());
    let mut missing = Admission::onboarding(AgentStatus::Ready);
    missing.rows.clear();
    let refused = missing.attach(None).await;
    assert_eq!((refused.answer, refused.sent.len()), (Err("other"), 1));
}

#[tokio::test]
async fn an_earlier_command_is_not_bound() {
    let command = Box::new(command_row_authority::command());
    let created = new_command(CommandReservationResult::Created(command.clone()));
    assert_eq!(created.ok().as_ref(), Some(&*command));
    let existing = new_command(CommandReservationResult::Existing(command));
    assert!(matches!(
        existing,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    let admission = Admission {
        exists: true,
        ..Admission::onboarding(AgentStatus::Ready)
    };
    let attached = admission.attach(None).await;
    assert_eq!(attached.answer, Err("conflict"));
    assert_eq!(attached.asked.len(), 1);
    assert!(attached.written().is_empty() && attached.binding().is_none());
}

#[tokio::test]
async fn a_bound_message_is_only_proved_again() {
    let silent = Admission {
        agent: agent_at(3),
        ..Admission::onboarding(AgentStatus::Ready)
    };
    let attached = silent.attach(None).await;
    assert_eq!((attached.answer, attached.sent.len()), (Ok(()), 0));
    assert_eq!(attached.agent, silent.agent);
    for bound in Bound::every() {
        let stored = Admission {
            agent: bound.agent.clone(),
            rows: bound.rows(),
            ..Admission::onboarding(AgentStatus::Ready)
        };
        let attached = stored.attach(None).await;
        assert_eq!(attached.answer, Ok(()));
        assert_eq!(attached.agent, bound.agent);
        assert_eq!(finds(&attached.sent)[..2], [COLLECTION, "agent_commands"]);
        let missing = Admission {
            rows: vec![],
            ..stored
        };
        let missing = missing.attach(None).await;
        assert_eq!(missing.answer, Err("corrupt"));
        for attached in [attached, missing] {
            assert!(attached.asked.is_empty() && attached.written().is_empty());
        }
    }
    for (has_message, is_bound, step) in [
        (false, false, AttachmentStep::Nothing),
        (false, true, AttachmentStep::Nothing),
        (true, false, AttachmentStep::Bind),
        (true, true, AttachmentStep::Prove),
    ] {
        assert_eq!(attachment_step(has_message, is_bound), step);
    }
}

#[tokio::test]
async fn only_the_startup_of_the_admission_is_bound() {
    for (status, startup) in [
        (AgentStatus::Starting, Some(4)),
        (AgentStatus::Starting, None),
        (AgentStatus::Ready, Some(3)),
    ] {
        let attached = Admission::onboarding(status).attach(startup).await;
        assert_eq!(attached.answer, Err("conflict"));
        assert!(attached.asked.is_empty() && attached.written().is_empty());
    }
    // The fixture Agent of a startup holds the operation that the tests above store.
    assert_eq!(starting().operation_lease().unwrap().op_id, "operation");
}

#[tokio::test]
async fn a_launch_names_its_binding_at_the_next_revision() {
    let admission = Admission::launched(false);
    let attached = admission.attach(None).await;
    assert_eq!(attached.answer, Ok(()));
    assert_eq!(attached.written(), [COLLECTION, "agents"]);

    let admission = Admission::launched(true);
    let launch = admission.launch.clone().unwrap();
    let attached = admission.attach(None).await;
    assert_eq!(attached.answer, Ok(()));
    assert_eq!(attached.written(), [COLLECTION, "agents", LAUNCHES]);
    let (filter, update) = statement(attached.sent.last().unwrap());
    let protocol = launch.input_protocol.as_ref().unwrap();
    assert_eq!(
        filter,
        doc! {
            "_id": launch.id.as_str(),
            "revision": 1_i64,
            "trigger_input_binding_sha256": {"$exists": false},
            "trigger_input_protocol": record_bson(protocol).unwrap(),
        }
    );
    let digest = attached.binding().unwrap().digest().unwrap();
    assert_eq!(
        update,
        doc! {"$set": {
            "trigger_input_binding_sha256": digest,
            "revision": 2_i64,
            "record.revision": 2_i64,
        }}
    );
    let moved = Admission {
        moved: Some(LAUNCHES),
        ..Admission::launched(true)
    };
    let moved = moved.attach(None).await;
    assert_eq!(moved.answer, Err("conflict"));
    assert!(moved.binding().is_none());

    let mut last = Admission::launched(true);
    last.launch.as_mut().unwrap().revision = i64::MAX as u64;
    let last = last.attach(None).await;
    assert_eq!(last.answer, Err("conflict"));
    assert_eq!(last.written(), [COLLECTION, "agents"]);
    assert_eq!(next_launch_revision(1), Some(2));
    assert_eq!(next_launch_revision(i64::MAX), None);
}

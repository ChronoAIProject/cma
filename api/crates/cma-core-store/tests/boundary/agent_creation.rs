//! A new Agent passes its gates, finds its parents and is written in one order.
use super::{
    admission_records::receipt,
    adoption_store::refusal,
    agent_admission::request,
    agent_admission_integrity,
    agent_admission_placement::{initiation, launch},
    agent_first_command::{asked, human, new_command, onboarding, trigger, Evidence},
    agent_reuse::{fixture, reservation},
    credit_check::{funded, judged, preflight},
    history_log::HistoryLog,
    mongo_peer::{found, Peer},
    pending_adoption::{sandbox, workspace},
};
use cma_core_store::{
    agent_admission::{
        creation::{rules::*, AdmissionCredit, *},
        first_command::rules::AdmissionPath,
        parent::ChildParent,
        records::{AdmissionReceipt, CreatedReceipt},
        reuse::ReuseWork,
        ADMISSION_INPUT,
    },
    agent_admission_errors::ApplyError,
    agent_log_segments::transaction_scope::TransactionScope,
    credit_standing::CheckParentCredit,
    sandbox_storage::event_append::EventAppendError,
    workspaces::workspace_document,
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    capabilities::{RuntimeCapabilities, RuntimeCapability},
    resource_access::ResourceActor,
    sandbox::{
        agent_io::AdmissionReceipt as CommandReceipt,
        store::{AgentAdmission, SandboxStoreError},
        AgentOrigin, AgentStatus, FirstMessageRecord, Sandbox, SandboxEvent, SandboxEventKind,
        Workspace, WorkspaceStatus,
    },
    trigger_domain::{LaunchInitiation, LaunchInputProtocol},
    LaunchId, SubjectId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};
use std::sync::Mutex;

/// Read one row under the name of a step, so that the peer sees the place of the step.
async fn step(
    store: &HistoryLog,
    name: &str,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let rows = fixture(store, name);
    let row = rows.find_one(doc! {}).session(session).await;
    row.map(|row| row.is_some()).map_err(ApplyError::Driver)
}

/// A step that ends the admission with its own error when it holds a row.
async fn pass(
    store: &HistoryLog,
    name: &'static str,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    if step(store, name, session).await? {
        let refused = SandboxStoreError::InvalidTransaction(name);
        return Err(ApplyError::Domain(refused));
    }
    Ok(())
}

/// The names of the steps that hold a row. Without one, every gate is open and nothing is stored.
fn gates() -> AdmissionGates<HistoryLog> {
    AdmissionGates {
        admit_binding: |store, _, session| Box::pin(pass(store, "binding", session)),
        read_launch: |store, _, session| {
            Box::pin(async move {
                let plain = step(store, "launch", session).await?;
                let recorded = step(store, "recorded_launch", session).await?;
                let mut found = launch();
                if recorded {
                    found.initiation = Some(initiation("human"));
                    found.input_protocol = Some(LaunchInputProtocol::capture(&found).unwrap());
                }
                Ok((plain || recorded).then_some(found))
            })
        },
        replay: |store, _, session| {
            Box::pin(async move {
                let stands = step(store, "replay", session).await?;
                let creation = agent_admission_integrity::creation(1);
                Ok(stands.then(|| AdmissionReceipt::Existing(Box::new(creation))))
            })
        },
        fence_initiation: |store, _, given, session| {
            assert_eq!(given, &initiation("human"));
            Box::pin(pass(store, "initiation", session))
        },
        seal_claim: |store, claim, session| {
            let asked = (claim.owner, claim.operation, claim.token);
            assert_eq!(asked, ("owner", "revive", "claim token"));
            Box::pin(async move { Ok(!step(store, "claim", session).await?) })
        },
        fence_publisher: |store, launch, session| {
            assert_eq!(launch.id.as_str(), "lch_one");
            Box::pin(async move { Ok(!step(store, "publisher", session).await?) })
        },
    }
}

fn steps() -> CreationSteps<HistoryLog> {
    CreationSteps {
        check_credit: funded,
        require_budget: |store, _, session| Box::pin(pass(store, "budget", session)),
        profile_is_pinned: |store, _, session| {
            Box::pin(async move { Ok(!step(store, "erased_profile", session).await?) })
        },
        require_frozen_profile: |store, _, _, _, session| {
            Box::pin(pass(store, "frozen_profile", session))
        },
        count_agents: |store, _, sandbox, _, session| {
            Box::pin(async move {
                let limit = u64::from(sandbox.limits.max_agents_per_workspace);
                let full = step(store, "full", session).await?;
                Ok(if full { limit } else { limit - 1 })
            })
        },
        take_prepared: |store, _, _, _, session| {
            Box::pin(async move {
                let prepared = step(store, "prepared", session).await?;
                let mut creation = agent_admission_integrity::creation(1);
                creation.agent.status = AgentStatus::Starting;
                creation.agent.ready_at = None;
                Ok(prepared.then_some(creation))
            })
        },
        record_provenance: |store, created, session| {
            assert_eq!(created.admission.agent_id, created.agent.id);
            assert_eq!(created.sandbox.id, created.agent.sandbox_id);
            Box::pin(async move {
                pass(store, "provenance", session).await?;
                Ok(receipt(false).provenance)
            })
        },
    }
}

/// An active Sandbox whose credential was not delivered yet.
fn parent() -> Sandbox {
    let mut parent = sandbox();
    parent.credential.delivered = false;
    parent
}

fn fields(sandbox: &Sandbox) -> Result<Document, SandboxStoreError> {
    Ok(doc! {"revision": sandbox.revision as i64})
}

/// One request, and the steps that hold a row for it.
#[derive(Clone)]
struct Case {
    admission: AgentAdmission,
    initiation: Option<LaunchInitiation>,
    token: Option<&'static str>,
    catalogue: bool,
    reuse_existing: bool,
    workspace: Workspace,
    rows: Vec<&'static str>,
    check_credit: CheckParentCredit<HistoryLog>,
    credit: AdmissionCredit<'static>,
}

struct Outcome {
    receipt: Result<AdmissionReceipt, ApplyError>,
    sent: Vec<Document>,
}

impl Case {
    fn new(mut admission: AgentAdmission) -> Self {
        // Only an Agent that can hold a conversation is admitted.
        admission.capabilities = RuntimeCapabilities::new([RuntimeCapability::Conversation]);
        let mut workspace = workspace();
        workspace.status = WorkspaceStatus::Ready;
        workspace.resolved_commit = Some("f".repeat(40));
        Self {
            admission,
            initiation: None,
            token: None,
            catalogue: false,
            reuse_existing: false,
            workspace,
            rows: vec![],
            check_credit: funded,
            credit: AdmissionCredit::Check(None),
        }
    }

    fn holding(mut self, rows: &[&'static str]) -> Self {
        self.rows.extend(rows);
        self
    }

    /// A Trigger whose Launch has recorded its own initiation.
    fn recorded() -> Self {
        let mut admission = request();
        admission.origin = AgentOrigin::Trigger {
            trigger_id: "trg_one".into(),
            launch_id: "lch_one".into(),
        };
        admission.created_by = Some(ResourceActor::Trigger {
            subject: SubjectId("owner".into()),
            launch_id: LaunchId("lch_one".into()),
        });
        let mut case = Self::new(admission).holding(&["recorded_launch"]);
        case.initiation = Some(initiation("human"));
        case
    }

    /// A lifecycle operation whose Agent was prepared, with a first message of its owner.
    fn onboarding() -> Self {
        let admission = asked(lifecycle(), Some(human("owner")));
        Self::new(admission).holding(&["prepared"])
    }

    async fn run(&self) -> Outcome {
        let (rows, stored) = (self.rows.clone(), Mutex::<Option<Document>>::default());
        let workspace = workspace_document(&self.workspace).unwrap();
        let peer = Peer::start(move |command| {
            if command.get_str("insert").ok() == Some("agents") {
                let new = command.get_array("documents").unwrap()[0].as_document();
                *stored.lock().unwrap() = new.cloned();
            }
            let on = command.get_str("find").ok()?;
            let row = match on {
                "workspaces" => Some(workspace.clone()),
                "sandboxes" => Some(doc! {"_id": "sbx_lifecycle"}),
                "agents" => stored.lock().unwrap().clone(),
                step => rows.contains(&step).then(|| doc! {"_id": step}),
            };
            found(command, row.into_iter().collect())
        })
        .await;
        let store = HistoryLog::new(&peer, Ok(vec![]));
        let (core, evidence) = (peer.store(), Evidence::new(&peer));
        let policies = fixture(&store, "resource_policies");
        let work = CreationWork {
            gates: gates(),
            read_sandbox: |_| Ok(parent()),
            reuse: ReuseWork {
                core: &core,
                log: store.logs(),
                evidence: evidence.rows(),
                reservation: reservation(&store, evidence.rows(), &policies),
                advance_sandbox: |_, _, _, _, _| panic!("no Agent is taken over"),
                attach_message: |store, launch, _, agent, fence, session| {
                    assert_eq!(fence, Some(1));
                    assert!(launch.is_none_or(|launch| launch.id.as_str() == "lch_one"));
                    Box::pin(async move {
                        if !step(store, "unattached", session).await? {
                            let bound = onboarding().0.conversation.first_message;
                            agent.conversation.first_message = bound;
                        }
                        Ok(())
                    })
                },
            },
            steps: CreationSteps {
                check_credit: self.check_credit,
                ..steps()
            },
            parent: ChildParent {
                store: &store,
                core: &core,
                replacement_fields: fields,
                member: |_, _| panic!("no member is asked for an active Sandbox"),
                revive: |_, _, _, _| panic!("an active Sandbox is not revived"),
                append_event: |store, session, sandbox, at, kind| {
                    Box::pin(async move {
                        let rows = fixture(store, "event");
                        let read = rows.find_one(doc! {}).session(session);
                        read.await.map_err(EventAppendError::Driver)?;
                        Ok(SandboxEvent {
                            sandbox_id: sandbox.clone(),
                            seq: 5,
                            appended_at: at,
                            kind,
                        })
                    })
                },
                record_saved: |store, session, _, _| {
                    Box::pin(async move {
                        let rows = fixture(store, "usage");
                        let read = rows.find_one(doc! {}).session(session);
                        read.await.map(|_| ()).map_err(EventAppendError::Driver)
                    })
                },
            },
            reservation: reservation(&store, evidence.rows(), &policies),
        };
        let asked = CreationRequest {
            admission: &self.admission,
            reuse_existing: self.reuse_existing,
            catalogue: self.catalogue,
            initiation: self.initiation.as_ref(),
            lifecycle_token: self.token,
            credit: self.credit,
        };
        let mut session = peer.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        peer.sent();
        let receipt = create(work, asked, &mut scope).await;
        Outcome {
            receipt,
            sent: peer.sent(),
        }
    }

    /// The refusal, and the last step before it.
    async fn refused(&self) -> (&'static str, String) {
        let outcome = self.run().await;
        let last = outcome.commands().pop().unwrap().1.to_owned();
        let refusal = match outcome.receipt.err().unwrap() {
            ApplyError::Domain(SandboxStoreError::InvalidTransaction(step)) => step,
            ApplyError::Domain(SandboxStoreError::Unavailable(text)) => {
                assert_eq!(text, "Agent admission lost its lifecycle claim");
                "claim"
            }
            ApplyError::Domain(SandboxStoreError::AgentLimitReached { limit, live }) => {
                assert_eq!(limit, live);
                "limit"
            }
            other => refusal(other),
        };
        (refusal, last)
    }
}

impl Outcome {
    fn commands(&self) -> Vec<(&str, &str)> {
        let commands = self.sent.iter().map(|command| {
            let name = command.keys().next().unwrap().as_str();
            (name, command.get_str(name).unwrap())
        });
        commands.collect()
    }

    fn created(&self) -> &CreatedReceipt {
        match &self.receipt {
            Ok(AdmissionReceipt::Created(receipt)) => receipt,
            Ok(_) => panic!("a new Agent"),
            Err(error) => panic!("no refusal: {error:?}"),
        }
    }

    /// The row of the new Agent as it was inserted.
    fn agent(&self) -> &Document {
        let inserted = |command: &&Document| command.get_str("insert").ok() == Some("agents");
        let command = self.sent.iter().find(inserted).unwrap();
        let rows = command.get_array("documents").unwrap();
        rows[0].as_document().unwrap()
    }

    /// The last change of the row of the new Agent.
    fn evidence(&self) -> &Document {
        let updated = |command: &&Document| command.get_str("update").ok() == Some("agents");
        let command = self.sent.iter().rfind(updated).unwrap();
        let updates = command.get_array("updates").unwrap();
        let change = updates[0].as_document().unwrap().get_document("u").unwrap();
        change.get_document("$set").unwrap()
    }
}

fn lifecycle() -> AgentOrigin {
    AgentOrigin::Lifecycle {
        operation_id: "revive".into(),
    }
}

/// The steps up to the search for a free place.
const GATES: [(&str, &str); 4] = [
    ("find", "binding"),
    ("find", "launch"),
    ("find", "recorded_launch"),
    ("find", "replay"),
];
const PARENTS: [(&str, &str); 4] = [
    ("update", "workspaces"),
    ("find", "workspaces"),
    ("find", "sandboxes"),
    ("find", "budget"),
];

#[tokio::test]
async fn a_new_agent_is_written_in_one_order() {
    let mut case = Case::new(request());
    case.catalogue = true;
    let outcome = case.run().await;
    let writes = [
        // The profile, the free place and the prepared Agent.
        ("find", "erased_profile"),
        ("find", "full"),
        ("find", "prepared"),
        ("find", "provenance"),
        // The log is new, and both parents advance.
        ("find", "agent_log"),
        ("update", "workspaces"),
        ("update", "sandboxes"),
        ("update", "sandboxes"),
        ("find", "usage"),
        ("insert", "worktrees"),
        ("insert", "agents"),
        ("insert", "agent_log"),
        // The evidence of the startup.
        ("find", "agents"),
        ("update", "agents"),
        ("find", "event"),
        ("find", "event"),
    ];
    let expected = [&GATES[..], &PARENTS[..], &writes[..]].concat();
    assert_eq!(outcome.commands(), expected);

    let created = outcome.created();
    let (agent, workspace) = (&created.creation.agent, &case.workspace);
    assert_eq!(agent.id, case.admission.agent_id);
    assert_eq!(agent.operation_lease().unwrap().op_fence, 1);
    assert_eq!(
        created.workspace.next_worktree_number,
        workspace.next_worktree_number + 1
    );
    assert_eq!(created.workspace.revision, workspace.revision + 1);
    assert_eq!(created.sandbox.revision, sandbox().revision + 1);
    assert_eq!(created.provenance, receipt(false).provenance);
    assert!(created.startup_command.is_none() && created.startup_hold.is_none());
    assert!(created.revival_event.is_none());
    let (workspace_id, worktree_id) = (workspace.id.clone(), agent.worktree_id.clone());
    assert_eq!(
        created.worktree_event.kind,
        SandboxEventKind::WorktreeCreated {
            workspace_id: workspace_id.clone(),
            worktree_id: worktree_id.clone(),
        }
    );
    assert_eq!(
        created.agent_event.kind,
        SandboxEventKind::AgentCreated {
            workspace_id,
            worktree_id,
            agent_id: agent.id.clone(),
        }
    );
    for event in [&created.worktree_event, &created.agent_event] {
        assert_eq!(event.appended_at, case.admission.event_at);
    }
    assert_eq!(outcome.agent().get(ADMISSION_INPUT), Some(&Bson::Null));
    assert_eq!(outcome.evidence().get("startup_command"), Some(&Bson::Null));
}

#[tokio::test]
async fn only_a_pinned_roster_is_admitted_without_a_credit_check() {
    let mut case = Case::new(request());
    case.check_credit = judged;
    let given: &'static _ = Box::leak(Box::new(preflight()));
    for (credit, read) in [
        (AdmissionCredit::Check(Some(given)), "credit"),
        (AdmissionCredit::Check(None), "unread_credit"),
    ] {
        // The owner is judged behind the parents and before the budget.
        case.credit = credit;
        let outcome = case.run().await;
        let judged = [&GATES[..], &PARENTS[..3], &[("find", read)]].concat();
        let commands = outcome.commands();
        assert_eq!(commands[..8], judged);
        assert_eq!(commands[8], PARENTS[3]);
        outcome.created();

        let outcome = case.clone().holding(&[read]).run().await;
        assert_eq!(outcome.commands(), judged);
        assert!(matches!(
            outcome.receipt,
            Err(ApplyError::Domain(SandboxStoreError::CreditRestricted))
        ));
    }
    // The creation of the Sandbox was judged before its roster is admitted.
    case.credit = AdmissionCredit::PinnedCreate;
    let outcome = case.holding(&["credit", "unread_credit"]).run().await;
    assert_eq!(outcome.commands()[4..8], PARENTS);
    outcome.created();
}

#[tokio::test]
async fn a_repeated_request_is_answered_before_new_work() {
    // Without a recorded initiation, the initiation is fenced before the only replay.
    let mut case = Case::new(request()).holding(&["replay"]);
    case.initiation = Some(initiation("human"));
    let outcome = case.run().await;
    let expected = [&GATES[..3], &[("find", "initiation"), ("find", "replay")]].concat();
    assert_eq!(outcome.commands(), expected);
    assert!(matches!(outcome.receipt, Ok(AdmissionReceipt::Existing(_))));
    // The initiation that the Launch recorded is replayed also after its worker has gone.
    let case = Case::recorded().holding(&["replay", "initiation"]);
    let outcome = case.run().await;
    assert_eq!(outcome.commands(), GATES);
    assert!(matches!(outcome.receipt, Ok(AdmissionReceipt::Existing(_))));
    // New work needs that worker, and looks for a replay again behind its fence.
    let mut lost = Case::recorded().holding(&["initiation"]);
    let expected = ("initiation", "initiation".to_owned());
    assert_eq!(lost.refused().await, expected);
    lost.rows.retain(|row| *row != "initiation");
    let outcome = lost.run().await;
    let expected = [&GATES[..], &[("find", "initiation"), ("find", "replay")]].concat();
    assert_eq!(outcome.commands()[..6], expected);
    outcome.created();
}

#[tokio::test]
async fn only_a_lifecycle_request_brings_a_claim() {
    let profile = AgentOrigin::WorkspaceProfile { index: 0 };
    for origin in [AgentOrigin::Manual, profile, trigger()] {
        assert_eq!(lifecycle_operation(&origin), None);
    }
    assert_eq!(lifecycle_operation(&lifecycle()), Some("revive"));
    let sealed = Ok(Some(("operation", "token")));
    assert_eq!(lifecycle_claim(Some("token"), Some("operation")), sealed);
    assert_eq!(lifecycle_claim(None, Some("operation")), Ok(None));
    assert_eq!(lifecycle_claim(None, None), Ok(None));
    assert_eq!(lifecycle_claim(Some("token"), None), Err(ForeignClaim));

    // Any other request with a claim is refused after its replay, before the claim is asked.
    let mut foreign = Case::new(request());
    foreign.token = Some("claim token");
    let expected = ("conflict", "replay".to_owned());
    assert_eq!(foreign.refused().await, expected);
    // The claim of the request itself is sealed before the parents are read.
    let mut own = Case::onboarding();
    own.token = Some("claim token");
    let outcome = own.run().await;
    let expected = [&GATES[..], &[("find", "claim")], &PARENTS[..]].concat();
    assert_eq!(outcome.commands()[..expected.len()], expected);
    outcome.created();
}

#[tokio::test]
async fn a_lost_gate_ends_the_admission() {
    assert!(gate_holds(None) && gate_holds(Some(true)) && !gate_holds(Some(false)));
    let mut claimed = Case::onboarding();
    claimed.token = Some("claim token");
    let mut catalogue = Case::new(request()).holding(&["erased_profile"]);
    catalogue.catalogue = true;
    for (case, refusal, last) in [
        (claimed.holding(&["claim"]), "claim", "claim"),
        (
            Case::recorded().holding(&["publisher"]),
            "conflict",
            "publisher",
        ),
        (
            catalogue.clone().holding(&["frozen_profile"]),
            "frozen_profile",
            "frozen_profile",
        ),
        (
            Case::new(request()).holding(&["binding"]),
            "binding",
            "binding",
        ),
        (
            Case::new(request()).holding(&["budget"]),
            "budget",
            "budget",
        ),
        (Case::new(request()).holding(&["full"]), "limit", "full"),
        (
            Case::new(request()).holding(&["provenance"]),
            "provenance",
            "provenance",
        ),
        (
            Case::new(request()).holding(&["agent_log"]),
            "other",
            "agent_log",
        ),
    ] {
        assert_eq!(case.refused().await, (refusal, last.to_owned()));
    }
    // A profile that was erased later is still good for a request that froze it.
    let frozen = catalogue.run().await;
    let asked = [("find", "erased_profile"), ("find", "frozen_profile")];
    assert_eq!(frozen.commands()[8..10], asked);
    frozen.created();
    // Without the catalogue no profile is asked.
    let own = Case::new(request()).run().await;
    assert!(!own.commands().contains(&asked[0]));
}

#[tokio::test]
async fn an_agent_to_take_over_is_searched_before_the_free_place() {
    let mut case = Case::new(request());
    case.reuse_existing = true;
    let outcome = case.run().await;
    let commands = outcome.commands();
    let searched = commands.iter().position(|step| *step == ("find", "agents"));
    let budget = commands.iter().position(|step| *step == ("find", "budget"));
    let place = commands.iter().position(|step| *step == ("find", "full"));
    assert!(budget < searched && searched < place && budget.is_some());
    outcome.created();
}

fn command() -> CommandReceipt {
    let bound = onboarding().0.conversation.first_message.unwrap();
    bound.common_binding.unwrap().receipt().clone()
}

fn message(outcome: &Outcome) -> Option<&FirstMessageRecord> {
    let agent = &outcome.created().creation.agent;
    agent.conversation.first_message.as_ref()
}

#[tokio::test]
async fn a_first_message_becomes_the_first_command() {
    use AdmissionPath::{NoFirstMessage, NonLifecycle, Onboarding, Trigger};
    for (path, named, origin) in [
        (NoFirstMessage, false, CommandOrigin::Nothing),
        (NonLifecycle, false, CommandOrigin::Reserved),
        (Trigger, true, CommandOrigin::Named),
        (Trigger, false, CommandOrigin::Conflict),
        (Onboarding, true, CommandOrigin::Named),
        (Onboarding, false, CommandOrigin::Unattached),
    ] {
        assert_eq!(command_origin(path, named), origin);
        assert_eq!(keeps_message(path), path != NonLifecycle);
    }

    // The message of a person leaves the Agent, and its command is reserved after the rows.
    let plain = Case::new(asked(AgentOrigin::Manual, None)).run().await;
    assert!(message(&plain).is_none());
    let record = plain.agent().get_document("record").unwrap();
    let conversation = record.get_document("conversation").unwrap();
    assert!(!matches!(
        conversation.get("first_message"),
        Some(Bson::Document(_))
    ));
    let reserved = plain.created().startup_command.as_ref().unwrap();
    let new = match new_command() {
        layer2_core::sandbox::agent_io::CommandReservationResult::Created(command) => command,
        _ => panic!("a new command"),
    };
    assert_eq!(reserved, &new.receipt);
    let stored = plain.evidence().get("startup_command");
    assert_eq!(stored, Some(&record_bson(reserved).unwrap()));

    // A Trigger and the onboarding take the command that their binding names.
    let mut launched = Case::recorded();
    launched.admission.first_message = asked(trigger(), None).first_message;
    for case in [launched.clone(), Case::onboarding()] {
        let bound = case.run().await;
        assert!(bound.commands().contains(&("find", "unattached")));
        assert!(message(&bound).is_some());
        assert_eq!(bound.created().startup_command, Some(command()));
    }
    // Without a binding each is refused with its own error, before the evidence is written.
    let unbound = launched.holding(&["unattached"]).refused().await;
    assert_eq!(unbound, ("conflict", "unattached".to_owned()));
    let unbound = Case::onboarding().holding(&["unattached"]);
    let text = "lifecycle first-message binding was not attached";
    assert_eq!(unbound.refused().await, (text, "unattached".to_owned()));
}

#[tokio::test]
async fn a_prepared_agent_is_taken_as_it_is() {
    let outcome = Case::new(request()).holding(&["prepared"]).run().await;
    let prepared = agent_admission_integrity::creation(1);
    let created = &outcome.created().creation;
    assert_eq!(created.worktree, prepared.worktree);
    assert_eq!(created.agent.revision, prepared.agent.revision);
    let planned = Case::new(request()).run().await;
    let planned = &planned.created().creation;
    assert_eq!((planned.worktree.revision, planned.agent.revision), (1, 1));
    assert_ne!(planned.worktree.name, prepared.worktree.name);
}

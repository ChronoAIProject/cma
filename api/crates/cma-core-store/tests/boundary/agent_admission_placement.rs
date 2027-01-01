//! The parents that take a new Agent, its limit, its launch and the rows that it starts with.
use super::{
    agent_admission::request,
    agent_admission_integrity::creation,
    agent_startup_projection::{expected, sent, steps},
    agent_startup_reservation::reserving,
    scripted_server::{accepted, found, matched, server, Commands},
};
use cma_core_store::{
    agent_admission::{
        placement::{
            insert_first_rows, open_parents, replays_before_fence, require_free_slot,
            require_new_log, require_profile_parent, revive_cause, rules::*,
        },
        ADMISSION_INPUT,
    },
    agent_admission_errors::ApplyError,
    agent_admission_integrity::initial_integrity,
    workspace_admission::rules::AdmissionKind,
    workspaces::workspace_document,
    worktrees::worktree_document,
    CoreStore,
};
use cma_kit_mongo::{read_record, record_bson};
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use layer2_core::{
    resource_access::ResourceActor,
    sandbox::{
        store::{AgentAdmission, SandboxStoreError},
        AgentOrigin, Sandbox, SandboxReviveCause, Workspace,
    },
    trigger_domain::{
        Launch, LaunchAuthorityClass, LaunchInitiation, LaunchInputProtocol, LaunchResolution,
        LaunchSeed, LaunchTrustManifest, PublicTriggerId, RequirementsSnapshot, ReviewRequirements,
        TriggerId,
    },
    LaunchId, SubjectId,
};
use mongodb::bson::{doc, Bson, Document};

const AT: &str = "2026-09-05T00:00:00Z";

fn domain(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => panic!("{error}"),
        ApplyError::AgentDuplicate => panic!("only the insert of an Agent reports this"),
    }
}

fn origins() -> [(AgentOrigin, AdmissionKind); 4] {
    let trigger = AgentOrigin::Trigger {
        trigger_id: "trg_one".into(),
        launch_id: "lch_one".into(),
    };
    let lifecycle = AgentOrigin::Lifecycle {
        operation_id: "operation".into(),
    };
    [
        (AgentOrigin::Manual, AdmissionKind::Manual),
        (
            AgentOrigin::WorkspaceProfile { index: 0 },
            AdmissionKind::Profile,
        ),
        (trigger, AdmissionKind::Trigger),
        (lifecycle, AdmissionKind::Lifecycle),
    ]
}

#[test]
fn every_origin_names_its_cause_and_its_parent() {
    let mut sandbox = reserving().claim.sandbox;
    for (origin, kind) in origins() {
        let cause = match kind {
            AdmissionKind::Trigger => SandboxReviveCause::TriggerLaunch,
            _ => SandboxReviveCause::AgentCreation,
        };
        assert_eq!(revive_cause(&origin), cause);
        assert_eq!(
            creation_cause(kind, "trigger", "agent") == "trigger",
            kind == AdmissionKind::Trigger
        );
        for status in [
            SandboxStatus::Provisioning,
            SandboxStatus::Active,
            SandboxStatus::Pausing,
            SandboxStatus::Paused,
            SandboxStatus::Reviving,
            SandboxStatus::Rotating,
            SandboxStatus::Retiring,
            SandboxStatus::Failed,
            SandboxStatus::Retired,
        ] {
            let ready = kind != AdmissionKind::Profile || status == SandboxStatus::Active;
            assert_eq!(profile_parent_ready(kind, status), ready);
            sandbox.status = status;
            let answer = require_profile_parent(&origin, &sandbox);
            assert_eq!(
                answer,
                ready
                    .then_some(())
                    .ok_or(SandboxStoreError::SandboxNotReady)
            );
        }
    }
}

#[test]
fn a_full_workspace_reports_its_counted_agents() {
    let mut sandbox = reserving().claim.sandbox;
    sandbox.limits.max_agents_per_workspace = 4;
    for (live, reported) in [
        (0, None),
        (3, None),
        (4, Some(4)),
        (255, Some(255)),
        (256, Some(255)),
    ] {
        let refused = reported.map(|live| SandboxStoreError::AgentLimitReached { limit: 4, live });
        assert_eq!(require_free_slot(live, &sandbox).err(), refused);
    }
}

pub(super) fn launch() -> Launch {
    let mut launch = Launch::new(LaunchSeed {
        trigger_id: TriggerId("trg_one".into()),
        revision_digest: "a".repeat(64),
        public_id: PublicTriggerId("pub_one".into()),
        owner: SubjectId("owner".into()),
        authority: LaunchAuthorityClass::SandboxCreator,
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
        has_first_message: false,
        command_key_hash: "b".repeat(64),
        command_fingerprint: "c".repeat(64),
        created_at: AT.into(),
    })
    .unwrap();
    launch.id = LaunchId("lch_one".into());
    launch
}

pub(super) fn initiation(actor: &str) -> LaunchInitiation {
    serde_json::from_value(serde_json::json!({
        "schema_version": 1,
        "launch_id": "lch_one",
        "trigger_id": "trg_one",
        "owner": "owner",
        "created_at": AT,
        "command_fingerprint": "c".repeat(64),
        "actor": {"kind": actor, "subject": "owner"},
    }))
    .unwrap()
}

#[test]
fn a_recorded_launch_needs_its_own_initiation() {
    let equal = |left: &u8, right: &u8| left == right;
    let [one, two] = [&1_u8, &2_u8];
    assert_eq!(
        recorded_initiation(true, Some(one), Some(one), equal),
        Ok(Some(one))
    );
    for (own, given) in [
        (Some(one), Some(two)),
        (Some(one), None),
        (None, Some(one)),
        (None, None),
    ] {
        assert_eq!(
            recorded_initiation(true, own, given, equal),
            Err(OtherInitiation)
        );
        assert_eq!(recorded_initiation(false, own, given, equal), Ok(None));
    }

    let [.., (origin, _), _] = origins();
    let admission = AgentAdmission {
        origin,
        created_by: Some(ResourceActor::Trigger {
            subject: SubjectId("owner".into()),
            launch_id: LaunchId("lch_one".into()),
        }),
        ..request()
    };
    let (own, other) = (initiation("human"), initiation("api"));
    let mut launch = launch();
    launch.initiation = Some(own.clone());
    let answer = |launch: Option<&Launch>, given: Option<&LaunchInitiation>, admission| {
        replays_before_fence(launch, given, admission)
    };
    // Without a recorded input nothing is compared.
    assert_eq!(answer(None, Some(&own), &admission), Ok(false));
    assert_eq!(answer(Some(&launch), Some(&other), &admission), Ok(false));

    launch.input_protocol = Some(LaunchInputProtocol::capture(&launch).unwrap());
    assert_eq!(answer(Some(&launch), Some(&own), &admission), Ok(true));
    let conflict = Err(SandboxStoreError::Conflict);
    assert_eq!(answer(Some(&launch), Some(&other), &admission), conflict);
    assert_eq!(answer(Some(&launch), None, &admission), conflict);
    // Layer 2 refuses an admission of another origin.
    let foreign = request();
    assert_eq!(answer(Some(&launch), Some(&own), &foreign), conflict);
    launch.initiation = None;
    assert_eq!(answer(Some(&launch), None, &admission), conflict);
}

fn read(document: &Document) -> Result<Sandbox, SandboxStoreError> {
    read_record(document, 1).map_err(SandboxStoreError::Corrupt)
}

#[derive(Clone)]
struct Held {
    fenced: i32,
    workspace: Option<Workspace>,
    sandbox: Option<Sandbox>,
}

fn held() -> Held {
    let claim = reserving().claim;
    let (mut workspace, mut sandbox) = (claim.workspace, claim.sandbox);
    workspace.status = WorkspaceStatus::Ready;
    sandbox.status = SandboxStatus::Active;
    sandbox.retired_at = None;
    Held {
        fenced: 1,
        workspace: Some(workspace),
        sandbox: Some(sandbox),
    }
}

async fn open(held: Held) -> (Result<(Workspace, Sandbox), SandboxStoreError>, Commands) {
    let (client, commands) =
        server(
            move |name, command| match (name, command.get_str(name).unwrap_or_default()) {
                ("update", _) => matched(held.fenced),
                ("find", "workspaces") => found(
                    held.workspace
                        .as_ref()
                        .map(|row| workspace_document(row).unwrap()),
                ),
                ("find", "sandboxes") => found(held.sandbox.as_ref().map(|sandbox| {
                    doc! {"document_schema_version": 1_i64, "record": record_bson(sandbox).unwrap()}
                })),
                _ => accepted(),
            },
        )
        .await;
    let store = CoreStore::new(client.database("cma"));
    let mut session = client.start_session().await.unwrap();
    let opened = open_parents(&store, read, &request(), &mut session).await;
    (opened.map_err(domain), commands)
}

#[tokio::test]
async fn a_new_agent_needs_parents_of_its_owner_that_take_it() {
    assert!(workspace_is_owned(Some("owner"), "owner"));
    assert!(!workspace_is_owned(Some("other"), "owner"));
    assert!(!workspace_is_owned(None, "owner"));
    assert_eq!(parent_refusal(None, "owner"), Some(ParentRefusal::Sandbox));
    for owner in ["owner", "other"] {
        for workspace in [
            WorkspaceStatus::Preparing,
            WorkspaceStatus::Ready,
            WorkspaceStatus::Removing,
            WorkspaceStatus::Failed,
            WorkspaceStatus::Removed,
        ] {
            for (bootstrap, accepts) in [(false, false), (false, true), (true, false), (true, true)]
            {
                let state = ParentState {
                    owner,
                    workspace,
                    bootstrap,
                    accepts,
                };
                let ready = workspace == WorkspaceStatus::Ready;
                let refusal = if owner == "other" || !(bootstrap || ready) {
                    Some(ParentRefusal::Workspace)
                } else {
                    (!bootstrap && !accepts).then_some(ParentRefusal::Sandbox)
                };
                assert_eq!(parent_refusal(Some(state), "owner"), refusal);
            }
        }
    }

    let all = [
        ("update", "workspaces"),
        ("find", "workspaces"),
        ("find", "sandboxes"),
    ];
    let stored = held();
    let (opened, commands) = open(stored.clone()).await;
    let (workspace, sandbox) = opened.unwrap();
    assert_eq!(Some(workspace), stored.workspace);
    assert_eq!(Some(sandbox), stored.sandbox);
    assert_eq!(steps(&commands), expected(&all));
    let fence = sent(&commands, "update", "updates");
    let filter = doc! {
        "_id": "wks_fixture",
        "channel_reuse_cleanup_execution": {"$exists": false},
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
    };
    assert_eq!(fence.get_document("q").unwrap(), &filter);
    let raised = doc! {"$inc": {"owned_workspace_admission_fence": 1_i64}};
    assert_eq!(fence.get_document("u").unwrap(), &raised);

    let changed = |change: fn(&mut Held)| {
        let mut changed = stored.clone();
        change(&mut changed);
        changed
    };
    let (no_workspace, no_sandbox) = (
        SandboxStoreError::WorkspaceNotReady,
        SandboxStoreError::SandboxNotReady,
    );
    for (held, error, reads) in [
        (changed(|held| held.fenced = 0), &no_workspace, 1),
        (changed(|held| held.workspace = None), &no_workspace, 2),
        (
            changed(|held| held.workspace.as_mut().unwrap().owner = SubjectId("other".into())),
            &no_workspace,
            2,
        ),
        (changed(|held| held.sandbox = None), &no_sandbox, 3),
        (
            changed(|held| held.sandbox.as_mut().unwrap().owner = SubjectId("other".into())),
            &no_workspace,
            3,
        ),
        (
            changed(|held| held.sandbox.as_mut().unwrap().status = SandboxStatus::Retiring),
            &no_sandbox,
            3,
        ),
    ] {
        let (refused, commands) = open(held).await;
        assert_eq!(refused.unwrap_err(), *error);
        assert_eq!(steps(&commands), expected(&all[..reads]));
    }
}

#[tokio::test]
async fn an_agent_with_a_log_is_not_new() {
    for (entry, new) in [(None, true), (Some(doc! {"_id": "entry"}), false)] {
        let (client, commands) = server(move |name, _| match name {
            "find" => found(entry.clone()),
            _ => accepted(),
        })
        .await;
        let store = CoreStore::new(client.database("cma"));
        let mut session = client.start_session().await.unwrap();
        let answer = require_new_log(&store, "agt_fixture", &mut session).await;
        let refused = answer.err().map(domain);
        assert_eq!(
            refused,
            (!new).then_some(SandboxStoreError::SequenceConflict)
        );
        assert_eq!(steps(&commands), expected(&[("find", "agent_log")]));
    }
}

#[tokio::test]
async fn a_new_agent_starts_with_three_rows() {
    let all = [
        ("insert", "worktrees"),
        ("insert", "agents"),
        ("insert", "agent_log"),
    ];
    let duplicate = 11000_i32;
    let denied = 13_i32;
    for (refused, code) in [
        (None, 0),
        (Some("worktrees"), duplicate),
        (Some("agents"), duplicate),
        (Some("agent_log"), duplicate),
        (Some("worktrees"), denied),
        (Some("agents"), denied),
        (Some("agent_log"), denied),
    ] {
        let (client, commands) = server(move |name, command| match name {
            "insert" if refused.is_some() && command.get_str(name).ok() == refused => {
                let error = doc! {"index": 0, "code": code, "errmsg": "denied fixture insert"};
                doc! {"ok": 1, "n": 0, "writeErrors": [error]}
            }
            "insert" => doc! {"ok": 1, "n": 1},
            _ => accepted(),
        })
        .await;
        let store = CoreStore::new(client.database("cma"));
        let mut session = client.start_session().await.unwrap();
        let mut creation = creation(1);
        let integrity = initial_integrity(&creation).unwrap();
        let first = Document::try_from(&integrity.documents[0]).unwrap();
        let proof = integrity.integrity.clone();
        let worktree = worktree_document(&creation.worktree).unwrap();
        let written =
            insert_first_rows(&store, &request(), &mut creation, integrity, &mut session).await;
        for command in commands
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.contains_key("insert"))
        {
            assert_eq!(command.get_document("lsid").unwrap(), session.id());
        }
        let Some(refused) = refused else {
            let rows = written.map_err(domain).unwrap();
            assert_eq!((rows.startup_fence, &rows.input), (1, &Bson::Null));
            let lease = creation.agent.operation_lease().unwrap();
            assert_eq!(lease.op_fence, 1);
            assert_eq!(steps(&commands), expected(&all));
            let sent: Vec<_> = commands
                .lock()
                .unwrap()
                .iter()
                .filter(|command| command.contains_key("insert"))
                .map(|command| command.get_array("documents").unwrap()[0].clone())
                .collect();
            let [written_worktree, agent, log] = sent.as_slice() else {
                panic!("three rows");
            };
            assert_eq!(written_worktree.as_document(), Some(&worktree));
            let agent = agent.as_document().unwrap();
            assert_eq!(agent.get(ADMISSION_INPUT), Some(&Bson::Null));
            assert_eq!(
                agent.get_document("agent_log_integrity_v1").unwrap(),
                &proof
            );
            assert_eq!(agent.get("op_lease"), Some(&record_bson(lease).unwrap()));
            assert_eq!(log.as_document(), Some(&first));
            continue;
        };
        let at = all.iter().position(|(_, on)| *on == refused).unwrap();
        assert_eq!(steps(&commands), expected(&all[..=at]));
        match (refused, code, written.err().unwrap()) {
            ("worktrees", 11000, ApplyError::Domain(SandboxStoreError::Duplicate)) => {}
            ("agents", 11000, ApplyError::AgentDuplicate) => {}
            ("agent_log", 11000, ApplyError::Domain(SandboxStoreError::SequenceConflict)) => {}
            (_, 13, ApplyError::Driver(error)) => {
                assert!(error.to_string().contains("denied fixture insert"));
            }
            (on, _, error) => panic!("{on} has another refusal: {error:?}"),
        }
    }
}

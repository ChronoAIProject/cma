//! The parents of an Agent are compared and held while a skill result is published.
use super::mongo_peer::{found, Peer};
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_log_segments::transaction_scope::TransactionScope,
    agent_worker_transaction::skill_result::{
        fence,
        rules::{needed_guard, stored_parent, SkillResultRefusal},
    },
    workspaces::workspace_document,
    worktrees::worktree_document,
};
use layer2_core::sandbox::{
    agent_live_skills::AgentSkillAdmissionOrigin,
    store::{AgentSkillResultGuard, AgentWorkMutation, SandboxStoreError},
    Agent, AgentSkillInstallStatus, AgentSkillInstallation, AgentWorkLease, RuntimeBinding,
    Sandbox, SandboxStatus, Workspace, WorkspaceStatus, Worktree, WorktreeStatus,
};
use mongodb::bson::{doc, Document};

const COMMIT: &str = "ffffffffffffffffffffffffffffffffffffffff";

/// An Agent with a pending skill, installed by the worker that holds its lease.
pub(super) fn agent() -> Agent {
    let mut agent = super::retained_decisions::agent();
    let skill = serde_json::json!({"source": "ornn", "id": "skill-fixture", "version": "1"});
    let mut installation = AgentSkillInstallation::new(serde_json::from_value(skill).unwrap());
    installation.origin = Some(AgentSkillAdmissionOrigin {
        operation_id: "install-skill:1".into(),
        originating_fence: 1,
    });
    agent.work.live_skills.push(installation);
    agent.work.lease = Some(AgentWorkLease {
        holder: "skill-worker".into(),
        fence: 2,
        expires_at: "2030-01-01T00:00:00Z".into(),
    });
    agent
}

fn sandbox() -> Sandbox {
    let mut sandbox = super::retained_decisions::sandbox();
    sandbox.status = SandboxStatus::Active;
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: Some("boot-fixture".into()),
        runtime_id: "runtime-fixture".into(),
        runtime_version: "test".into(),
        provision_generation: Some(2),
        bound_at: sandbox.created_at.clone(),
    });
    sandbox
}

fn workspace() -> Workspace {
    let mut workspace = super::workspace_removal_children::workspace();
    workspace.status = WorkspaceStatus::Ready;
    workspace.resolved_commit = Some(COMMIT.into());
    workspace
}

fn worktree(agent: &Agent) -> Worktree {
    Worktree {
        id: agent.worktree_id.clone(),
        agent_id: Some(agent.id.clone()),
        workspace_id: agent.workspace_id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        owner: agent.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: COMMIT.into(),
        status: WorktreeStatus::Ready,
        revision: 4,
    }
}

fn guard(agent: &Agent) -> AgentSkillResultGuard {
    AgentSkillResultGuard::capture(agent, &sandbox(), &workspace(), &worktree(agent)).unwrap()
}

/// The publication of the finished installation.
fn result(current: &Agent, status: AgentSkillInstallStatus) -> AgentWorkMutation {
    let mut next = current.clone();
    next.work.live_skills.last_mut().unwrap().status = status;
    AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: "skill-worker".into(),
        fence: 2,
        agent: next,
        worktree: None,
        appended_at: "2026-09-05T00:02:00Z".into(),
        sandbox_event: None,
        agent_logs: vec![],
    }
}

/// The row of the peer carries only the revision; the application decodes its own Sandbox rows.
fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    let revision = row
        .get_i64("revision")
        .map_err(|_| SandboxStoreError::Corrupt("sandbox fixture".into()))?;
    let mut sandbox = sandbox();
    sandbox.revision = revision as u64;
    Ok(sandbox)
}

/// The stored parents in the order in which they are read.
fn parents(agent: &Agent) -> [Document; 3] {
    [
        doc! {"_id": agent.sandbox_id.as_str(), "revision": 7_i64},
        workspace_document(&workspace()).unwrap(),
        worktree_document(&worktree(agent)).unwrap(),
    ]
}

const PARENTS: [&str; 3] = ["sandboxes", "workspaces", "worktrees"];

struct Attempt {
    answer: Result<(), ApplyError>,
    sent: Vec<Document>,
}

/// Publish against these stored parents. The write to `moved` matches no row.
async fn attempt(
    current: &Agent,
    mutation: &AgentWorkMutation,
    guard: Option<&AgentSkillResultGuard>,
    rows: [Option<Document>; 3],
    moved: Option<&'static str>,
) -> Attempt {
    let peer = Peer::start(move |command| {
        if let Ok(collection) = command.get_str("find") {
            let at = PARENTS.iter().position(|name| *name == collection)?;
            return found(command, rows[at].iter().cloned().collect());
        }
        let collection = command.get_str("update").ok()?;
        let count = i32::from(moved != Some(collection));
        Some(doc! {"ok": 1, "n": count, "nModified": count})
    })
    .await;
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let answer = fence(
        &peer.store(),
        current,
        mutation,
        guard,
        read_sandbox,
        &mut scope,
    )
    .await;
    Attempt {
        answer,
        sent: peer.sent(),
    }
}

fn domain(answer: Result<(), ApplyError>) -> SandboxStoreError {
    match answer {
        Err(ApplyError::Domain(error)) => error,
        Err(ApplyError::Driver(error)) => panic!("{error}"),
        Err(ApplyError::AgentDuplicate) => panic!("no Agent is inserted here"),
        Ok(()) => panic!("the result was accepted"),
    }
}

#[tokio::test]
async fn exactly_a_pending_skill_carries_a_guard() {
    assert_eq!(needed_guard(true, Some(7)), Ok(Some(7)));
    assert_eq!(needed_guard::<u8>(false, None), Ok(None));
    let mismatch = Err(SkillResultRefusal::GuardMismatch);
    assert_eq!(needed_guard::<u8>(true, None), mismatch);
    assert_eq!(needed_guard(false, Some(7_u8)), mismatch);

    // Only a finished installation is a skill result.
    let agent = agent();
    let guard = guard(&agent);
    let pending = agent.work.live_skills[0].status;
    for (status, needed) in [
        (AgentSkillInstallStatus::Installed, true),
        (AgentSkillInstallStatus::Failed, true),
        (pending, false),
    ] {
        let mutation = result(&agent, status);
        for given in [true, false] {
            let rows = parents(&agent).map(Some);
            let attempt = attempt(&agent, &mutation, given.then_some(&guard), rows, None).await;
            if given == needed {
                assert!(attempt.answer.is_ok(), "{status:?} {given}");
                assert_eq!(attempt.sent.len(), if given { 6 } else { 0 });
            } else {
                assert_eq!(domain(attempt.answer), SandboxStoreError::Conflict);
                assert!(attempt.sent.is_empty(), "{status:?} {given}");
            }
        }
    }
}

#[tokio::test]
async fn every_parent_is_read_compared_and_held() {
    let agent = agent();
    let mutation = result(&agent, AgentSkillInstallStatus::Installed);
    let guard = guard(&agent);
    let rows = parents(&agent);
    let stored = rows.clone().map(Some);
    let Attempt { answer, sent } =
        attempt(&agent, &mutation, Some(&guard), stored.clone(), None).await;
    assert!(answer.is_ok());
    assert_eq!(sent.len(), 6);
    for (command, (name, row)) in sent[..3].iter().zip(PARENTS.iter().zip(&rows)) {
        assert_eq!(command.get_str("find").unwrap(), *name);
        assert_eq!(
            command.get_document("filter").unwrap(),
            &doc! {"_id": row.get_str("_id").unwrap()}
        );
    }
    for (command, (name, row)) in sent[3..].iter().zip(PARENTS.iter().zip(&rows)) {
        assert_eq!(command.get_str("update").unwrap(), *name);
        let updates = command.get_array("updates").unwrap();
        assert_eq!(updates.len(), 1);
        let update = updates[0].as_document().unwrap();
        assert_eq!(
            update.get_document("u").unwrap(),
            &doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}}
        );
        let filter = update.get_document("q").unwrap().to_string();
        let id = row.get_str("_id").unwrap();
        let revision = row.get_i64("revision").unwrap();
        for part in [
            format!("\"_id\": \"{id}\""),
            format!("\"revision\": {revision}"),
            "\"document_schema_version\"".into(),
            "\"owned_workspace_cleanup_admission_v1\": { \"$exists\": false }".into(),
            "\"channel_reuse_cleanup_execution\": { \"$exists\": false }".into(),
        ] {
            assert!(filter.contains(&part), "{name}: {part} in {filter}");
        }
    }
    for command in &sent {
        assert_eq!(command.get("txnNumber"), sent[0].get("txnNumber"));
        assert_eq!(command.get("lsid"), sent[0].get("lsid"));
        assert!(!command.get_bool("autocommit").unwrap());
    }

    // A parent that the guard does not know is refused before the first write.
    let mut other = workspace();
    other.path = "/home/cma/other".into();
    let mut changed = stored.clone();
    changed[1] = Some(workspace_document(&other).unwrap());
    let Attempt { answer, sent } = attempt(&agent, &mutation, Some(&guard), changed, None).await;
    assert_eq!(domain(answer), SandboxStoreError::Conflict);
    assert_eq!(sent.len(), 3);
}

#[tokio::test]
async fn a_missing_or_unreadable_parent_ends_the_publication() {
    assert_eq!(stored_parent(Some(7)), Ok(7));
    let missing = Err(SkillResultRefusal::ParentMissing);
    assert_eq!(stored_parent::<u8>(None), missing);

    let agent = agent();
    let mutation = result(&agent, AgentSkillInstallStatus::Failed);
    let guard = guard(&agent);
    for at in 0..PARENTS.len() {
        let mut rows = parents(&agent).map(Some);
        rows[at] = None;
        let read = attempt(&agent, &mutation, Some(&guard), rows, None).await;
        assert_eq!(domain(read.answer), SandboxStoreError::NotFound);
        assert_eq!(read.sent.len(), at + 1, "{}", PARENTS[at]);

        let mut rows = parents(&agent).map(Some);
        rows[at] = Some(doc! {"_id": "unreadable"});
        let read = attempt(&agent, &mutation, Some(&guard), rows, None).await;
        let error = domain(read.answer);
        assert!(matches!(error, SandboxStoreError::Corrupt(_)), "{error:?}");
        assert_eq!(read.sent.len(), at + 1, "{}", PARENTS[at]);
    }
}

#[tokio::test]
async fn a_parent_that_moved_on_is_a_conflict() {
    let agent = agent();
    let mutation = result(&agent, AgentSkillInstallStatus::Installed);
    let guard = guard(&agent);
    for (at, moved) in PARENTS.into_iter().enumerate() {
        let rows = parents(&agent).map(Some);
        let write = attempt(&agent, &mutation, Some(&guard), rows, Some(moved)).await;
        assert_eq!(domain(write.answer), SandboxStoreError::Conflict, "{moved}");
        assert_eq!(write.sent.len(), 4 + at, "no write follows {moved}");
    }
}

#[tokio::test]
async fn each_refusal_has_its_own_error() {
    let agent = agent();
    let mutation = result(&agent, AgentSkillInstallStatus::Installed);
    let guard = guard(&agent);
    for (refusal, given, stored, error) in [
        (
            SkillResultRefusal::GuardMismatch,
            None,
            true,
            SandboxStoreError::Conflict,
        ),
        (
            SkillResultRefusal::ParentMissing,
            Some(&guard),
            false,
            SandboxStoreError::NotFound,
        ),
    ] {
        let rows = parents(&agent).map(|row| stored.then_some(row));
        let answer = attempt(&agent, &mutation, given, rows, None).await.answer;
        assert_eq!(domain(answer), error, "{refusal:?}");
    }
}

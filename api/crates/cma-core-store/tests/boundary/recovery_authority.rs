//! The access decision of a capacity recovery, asked again in its transaction.
use super::agent_log_legacy_proof::agent_at;
use super::mongo_peer::{found, Peer};
use super::pending_adoption::{read_sandbox, sandbox, workspace, worktree};
use async_trait::async_trait;
use cma_core_store::{
    agent_capacity_recovery::{
        authority::{rules::*, *},
        parent_fence::recovery_parent_fence_write,
    },
    agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError},
    workspaces::workspace_document,
    worktrees::worktree_document,
};
use layer2_core::{
    ids::{SandboxId, SubjectId},
    resource_access::{
        AccessDecision, AuthorizedResource, CallerContext, MembershipError, OrganizationAuthority,
        OrganizationChoice, ResourceAccessService, ResourceAccessSnapshot, ResourceAccessStore,
        ResourceAccessStoreError, ResourceActor, ResourceCapability, ResourceLineage,
        ResourceOwner, ResourcePolicyRecord, ResourceSelector, ResourceShare, ResourceShareStore,
        ResourceTarget, ShareMode, ShareMutation, ShareMutationReceipt,
    },
    sandbox::{
        store::{PageRequest, SandboxStoreError},
        Agent, AgentListQuery, AgentStatus, OwnerSandboxQuery,
    },
    Authorization, Caller, Capability,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

const CREATED: &str = "2026-01-02T03:04:05Z";

#[test]
fn a_recovery_needs_the_whole_lineage() {
    assert_eq!(
        whole_lineage(Some(1), Some("w"), Some('t')),
        Some((1, "w", 't'))
    );
    assert_eq!(whole_lineage(None::<u8>, Some("w"), Some('t')), None);
    assert_eq!(whole_lineage(Some(1), None::<&str>, Some('t')), None);
    assert_eq!(whole_lineage(Some(1), Some("w"), None::<char>), None);
}

#[test]
fn a_policy_must_stay_as_it_was() {
    let cases = [
        (None, None, true),
        (Some(&3), Some(&3), true),
        (Some(&4), Some(&3), false),
        (Some(&3), None, false),
        (None, Some(&3), false),
    ];
    for (current, granted, unchanged) in cases {
        assert_eq!(policy_unchanged(current, granted, u64::eq), unchanged);
    }
}

#[test]
fn a_decision_holds_only_for_the_same_access() {
    let granted = (1_u64, "lineage", vec!['s']);
    let cases = [
        (granted.clone(), true),
        ((2, "lineage", vec!['s']), false),
        ((1, "another", vec!['s']), false),
        ((1, "lineage", vec!['s', 't']), false),
        ((1, "lineage", vec![]), false),
    ];
    for (current, unchanged) in &cases {
        let answer = access_unchanged(
            parts(current),
            parts(&granted),
            u64::eq,
            <&str as PartialEq>::eq,
            Vec::eq,
        );
        assert_eq!(answer, *unchanged, "{current:?}");
    }
}

fn parts<'a>(of: &'a (u64, &'static str, Vec<char>)) -> Access<'a, u64, &'static str, Vec<char>> {
    Access {
        scope: &of.0,
        lineage: &of.1,
        shares: &of.2,
    }
}

#[test]
fn only_an_operator_keeps_the_authority() {
    use ResourceCapability::*;
    let every = [
        ViewDetails,
        ViewHistory,
        ViewArtifacts,
        ViewFiles,
        Interact,
        ResolveApproval,
        OperateAgent,
        ManageSandbox,
        ManageBridge,
        ManageSharing,
    ];
    for capability in every {
        let answer = operates(&AccessDecision::guild_launch(capability));
        assert_eq!(answer.is_ok(), capability == OperateAgent, "{capability:?}");
        if let Err(refused) = answer {
            assert!(matches!(
                refused,
                TransactionLogError::Domain(SandboxStoreError::InvalidTransaction(
                    "current capacity recovery authorization is required"
                ))
            ));
        }
    }
}

/// An Agent whose log holds one entry, with the conversation of its runtime.
pub(super) fn stored_agent() -> Agent {
    let mut agent = agent_at(1);
    agent.conversation.conversation_id = Some("conversation".into());
    agent
}

/// The rows of the application carry only what these tests change.
fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
    let mut agent = stored_agent();
    agent.revision = revision(row).ok_or(SandboxStoreError::Conflict)?;
    if row.get_str("status").ok() == Some("failed") {
        agent.status = AgentStatus::Failed;
    }
    Ok(agent)
}

fn read_policy(row: &Document) -> Result<ResourcePolicyRecord, ResourceAccessStoreError> {
    Ok(policy(
        revision(row).ok_or(ResourceAccessStoreError::Corrupt)?,
    ))
}

fn read_share(
    sandbox: &SandboxId,
    row: &Document,
) -> Result<ResourceShare, ResourceAccessStoreError> {
    let id = row
        .get_str("_id")
        .map_err(|_| ResourceAccessStoreError::Corrupt)?;
    let revision = revision(row).ok_or(ResourceAccessStoreError::Corrupt)?;
    Ok(share(sandbox, id, revision))
}

fn revision(row: &Document) -> Option<u64> {
    row.get_i64("revision").ok().map(|revision| revision as u64)
}

fn policy(revision: u64) -> ResourcePolicyRecord {
    ResourcePolicyRecord {
        sandbox_id: sandbox().id,
        sandbox_created_at: sandbox().created_at,
        owner: ResourceOwner::Person {
            subject: sandbox().owner,
        },
        organization_evidence: None,
        revision,
    }
}

fn share(sandbox: &SandboxId, id: &str, revision: u64) -> ResourceShare {
    ResourceShare {
        id: id.into(),
        owner: ResourceOwner::Person {
            subject: self::sandbox().owner,
        },
        selector: ResourceSelector::Sandbox {
            sandbox_id: sandbox.clone(),
        },
        target_org_id: SubjectId("org".into()),
        link: None,
        mode: ShareMode::View,
        issuer_actor: ResourceActor::Human {
            subject: self::sandbox().owner,
        },
        created_at: CREATED.into(),
        revoked_at: None,
        revision,
    }
}

/// What the original decision saw: a policy at revision 6 and two shares.
pub(super) fn granted() -> ResourceAccessSnapshot {
    let agent = stored_agent();
    let worktree = worktree(&agent);
    let sandbox = sandbox();
    let shares = vec![share(&sandbox.id, "one", 2), share(&sandbox.id, "two", 3)];
    ResourceAccessSnapshot {
        lineage: ResourceLineage {
            sandbox,
            workspace: Some(workspace()),
            worktree: Some(worktree),
            agent: Some(agent),
        },
        policy: Some(policy(6)),
        shares,
    }
}

/// An access store with one answer. It counts how often it was asked.
pub(super) struct Answer {
    pub(super) snapshot: Result<ResourceAccessSnapshot, ResourceAccessStoreError>,
    pub(super) asked: AtomicUsize,
}

type Snapshots = Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError>;

#[async_trait]
impl ResourceAccessStore for Answer {
    async fn organization_sandboxes(&self, _: &SubjectId, _: &OwnerSandboxQuery) -> Snapshots {
        unreachable!("a recovery asks for one Agent")
    }
    async fn shared_sandboxes(
        &self,
        _: &SubjectId,
        _: &[SubjectId],
        _: &OwnerSandboxQuery,
    ) -> Snapshots {
        unreachable!("a recovery asks for one Agent")
    }
    async fn organization_agents(
        &self,
        _: &SubjectId,
        _: &AgentListQuery,
        _: &PageRequest,
    ) -> Snapshots {
        unreachable!("a recovery asks for one Agent")
    }
    async fn resource_access_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        let agent_id = stored_agent().id;
        assert_eq!(target, &ResourceTarget::Agent { agent_id });
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.snapshot.clone()
    }
}

#[async_trait]
impl ResourceShareStore for Answer {
    async fn share_mutation_receipt(
        &self,
        _: &str,
    ) -> Result<Option<ShareMutationReceipt>, ResourceAccessStoreError> {
        unreachable!("a recovery shares nothing")
    }
    async fn mutate_share(
        &self,
        _: ShareMutation,
    ) -> Result<ShareMutationReceipt, ResourceAccessStoreError> {
        unreachable!("a recovery shares nothing")
    }
    async fn resource_share(
        &self,
        _: &str,
    ) -> Result<Option<ResourceShare>, ResourceAccessStoreError> {
        unreachable!("a recovery shares nothing")
    }
}

struct NoOrganizations;

#[async_trait]
impl OrganizationAuthority for NoOrganizations {
    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        unreachable!("the owner is a person")
    }
    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        unreachable!("the owner is a person")
    }
}

/// The decision of the real access service for the personal owner of this snapshot.
pub(super) async fn authorized(snapshot: ResourceAccessSnapshot) -> AuthorizedResource {
    let owner = snapshot.lineage.sandbox.owner.clone();
    let store = Answer {
        snapshot: Ok(snapshot),
        asked: AtomicUsize::new(0),
    };
    let access = ResourceAccessService::new(Arc::new(store), Arc::new(NoOrganizations));
    let caller = Caller::new(owner, Authorization::new([Capability::UseOwnSandboxes]));
    let target = ResourceTarget::Agent {
        agent_id: stored_agent().id,
    };
    let decision = access
        .authorize_personal(&caller, &target, ResourceCapability::OperateAgent)
        .await;
    decision.unwrap_or_else(|refused| panic!("{refused}"))
}

#[tokio::test]
async fn an_authorized_caller_keeps_its_own_decision() {
    let mut decision = authorized(granted()).await;
    assert_eq!(RecoveryAuthority::snapshot(&decision), &granted());
    let request = super::recovery_carrier_fixture::work().request;
    assert!(decision.require().is_ok() && decision.require_request(&request).is_ok());
    decision.decision = AccessDecision::guild_launch(ResourceCapability::Interact);
    assert!(decision.require().is_err() && decision.require_request(&request).is_err());
}

/// One stored row: its collection, its key and its content.
pub(super) type Row = (&'static str, String, Document);

pub(super) fn rows() -> Vec<Row> {
    let agent = stored_agent();
    let row = |revision: u64| doc! {"revision": revision as i64};
    let shared = |id: &str, revision: i64| doc! {"_id": id, "revision": revision};
    vec![
        ("agents", agent.id.0.clone(), row(agent.revision)),
        (
            "sandboxes",
            agent.sandbox_id.0.clone(),
            row(sandbox().revision),
        ),
        (
            "workspaces",
            agent.workspace_id.0.clone(),
            workspace_document(&workspace()).unwrap(),
        ),
        (
            "worktrees",
            agent.worktree_id.0.clone(),
            worktree_document(&worktree(&agent)).unwrap(),
        ),
        ("resource_policies", agent.sandbox_id.0.clone(), row(6)),
        ("resource_shares", "one".into(), shared("one", 2)),
        ("resource_shares", "two".into(), shared("two", 3)),
    ]
}

async fn peer(rows: Vec<Row>) -> Peer {
    Peer::start(move |command| {
        let collection = command.get_str("find").ok()?;
        let id = command.get_document("filter").unwrap().get_str("_id").ok();
        let matching = rows
            .iter()
            .filter(|(name, key, _)| *name == collection && Some(key.as_str()) == id);
        found(command, matching.map(|(_, _, row)| row.clone()).collect())
    })
    .await
}

pub(super) struct Collections([Collection<Document>; 6]);

impl Collections {
    pub(super) fn new(peer: &Peer) -> Self {
        let database = peer.client.database("peer_fixture");
        Self(
            [
                "agents",
                "sandboxes",
                "workspaces",
                "worktrees",
                "resource_policies",
                "resource_shares",
            ]
            .map(|name| database.collection(name)),
        )
    }

    pub(super) fn records(&self) -> RecoveryLineageStore<'_> {
        let [agents, sandboxes, workspaces, worktrees, policies, shares] = &self.0;
        RecoveryLineageStore {
            agents,
            sandboxes,
            workspaces,
            worktrees,
            policies,
            shares,
            read_agent,
            read_sandbox,
            read_policy,
            read_share,
        }
    }
}

/// Capture the rows against the snapshot. Gives the answer and the collections that were read.
async fn captured(
    rows: Vec<Row>,
    snapshot: &ResourceAccessSnapshot,
) -> (Result<Authority, TransactionLogError>, Vec<String>) {
    let peer = peer(rows).await;
    let collections = Collections::new(&peer);
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let mut decision = authorized(granted()).await;
    decision.snapshot = snapshot.clone();
    let answer = capture(
        &collections.records(),
        &decision,
        &stored_agent().id,
        &mut scope,
    )
    .await;
    let sent = peer.sent();
    let first = sent[0].get_i64("txnNumber").unwrap();
    assert!(sent
        .iter()
        .all(|command| command.get_i64("txnNumber").ok() == Some(first)));
    let read = sent
        .iter()
        .map(|command| command.get_str("find").unwrap().to_owned());
    (answer, read.collect())
}

pub(super) const ORDER: [&str; 7] = [
    "agents",
    "sandboxes",
    "workspaces",
    "worktrees",
    "resource_policies",
    "resource_shares",
    "resource_shares",
];

fn conflict<T>(answer: &Result<T, TransactionLogError>) -> bool {
    matches!(
        answer,
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
    )
}

#[tokio::test]
async fn a_captured_access_must_be_unchanged() {
    let (answer, read) = captured(rows(), &granted()).await;
    let authority = answer.unwrap_or_else(|_| panic!("the unchanged access holds"));
    assert_eq!(read, ORDER);
    let context = authority
        .context()
        .unwrap_or_else(|_| panic!("a whole lineage"));
    assert_eq!(context.agent, &stored_agent());
    assert_eq!(context.sandbox, &sandbox());
    assert_eq!(context.workspace, &workspace());
    assert_eq!(context.worktree, &worktree(&stored_agent()));
}

#[tokio::test]
async fn every_missing_record_ends_the_capture() {
    for (missing, reads) in [(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (6, 7)] {
        let mut rows = rows();
        let (name, ..) = rows.remove(missing);
        let (answer, read) = captured(rows, &granted()).await;
        assert_eq!(read, ORDER[..reads], "{name}");
        let absent = matches!(
            answer,
            Err(TransactionLogError::Domain(SandboxStoreError::NotFound))
        );
        assert_eq!(absent, name == "agents", "{name}");
        assert_eq!(conflict(&answer), name != "agents", "{name}");
    }
}

#[tokio::test]
async fn every_changed_record_is_refused() {
    type Change = fn(&mut ResourceAccessSnapshot);
    let changes: [(&str, Change, usize); 8] = [
        (
            "agent",
            |s| s.lineage.agent.as_mut().unwrap().revision += 1,
            7,
        ),
        ("sandbox", |s| s.lineage.sandbox.revision += 1, 7),
        (
            "workspace",
            |s| s.lineage.workspace.as_mut().unwrap().revision += 1,
            7,
        ),
        (
            "worktree",
            |s| s.lineage.worktree.as_mut().unwrap().revision += 1,
            7,
        ),
        ("policy", |s| s.policy.as_mut().unwrap().revision += 1, 5),
        ("absent policy", |s| s.policy = None, 5),
        ("first share", |s| s.shares[0].revision += 1, 7),
        (
            "second share",
            |s| s.shares[1].mode = ShareMode::ViewWrite,
            7,
        ),
    ];
    for (case, change, reads) in changes {
        let mut snapshot = granted();
        change(&mut snapshot);
        let (answer, read) = captured(rows(), &snapshot).await;
        assert!(conflict(&answer), "{case}");
        assert_eq!(read, ORDER[..reads], "{case}");
    }
}

/// Each share is read by its own ID, so the order of a snapshot decides nothing and is kept.
#[tokio::test]
async fn the_shares_are_compared_in_the_order_of_the_snapshot() {
    let mut snapshot = granted();
    snapshot.shares.swap(0, 1);
    let (answer, read) = captured(rows(), &snapshot).await;
    assert_eq!(read, ORDER);
    assert!(answer.is_ok(), "the same shares hold");
}

#[tokio::test]
async fn too_many_shares_are_refused_before_a_share_is_read() {
    let mut snapshot = granted();
    let share = snapshot.shares[0].clone();
    let limit = layer2_core::resource_access::MAX_ACTIVE_RESOURCE_SHARES;
    snapshot.shares = vec![share; limit + 1];
    let (answer, read) = captured(rows(), &snapshot).await;
    assert!(conflict(&answer));
    assert_eq!(read, ORDER[..5]);
}

#[tokio::test]
async fn every_parent_is_fenced_at_its_revision() {
    let agent = stored_agent();
    let parents = [
        ("sandboxes", agent.sandbox_id.0.clone(), sandbox().revision),
        (
            "workspaces",
            agent.workspace_id.0.clone(),
            workspace().revision,
        ),
        (
            "worktrees",
            agent.worktree_id.0.clone(),
            worktree(&agent).revision,
        ),
    ];
    for lost in [None, Some(0), Some(1), Some(2)] {
        let rows = rows();
        let refused = lost.map(|parent: usize| parents[parent].0);
        let peer = Peer::start(move |command| {
            if let Ok(collection) = command.get_str("find") {
                let id = command.get_document("filter").unwrap().get_str("_id").ok();
                let matching = rows
                    .iter()
                    .filter(|(name, key, _)| *name == collection && Some(key.as_str()) == id);
                return found(command, matching.map(|(_, _, row)| row.clone()).collect());
            }
            let collection = command.get_str("update").ok()?;
            (Some(collection) == refused).then(|| doc! {"ok": 1, "n": 0, "nModified": 0})
        })
        .await;
        let collections = Collections::new(&peer);
        let records = collections.records();
        let mut session = peer.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let decision = authorized(granted()).await;
        let authority = capture(&records, &decision, &agent.id, &mut scope)
            .await
            .unwrap_or_else(|_| panic!("the unchanged access holds"));
        peer.sent();
        let answer = fence_parents(&records, &authority, &mut scope).await;
        assert_eq!(answer.is_ok(), lost.is_none());
        assert_eq!(conflict(&answer), lost.is_some());
        let sent = peer.sent();
        assert_eq!(sent.len(), lost.map_or(3, |parent| parent + 1));
        for (command, (collection, id, revision)) in sent.iter().zip(&parents) {
            let (filter, update) =
                recovery_parent_fence_write(id, 1, *revision as i64, agent.owner.as_str());
            assert_eq!(command.get_str("update").ok(), Some(*collection));
            let write = command.get_array("updates").unwrap()[0]
                .as_document()
                .unwrap();
            let filter = super::publication_parents::sent_filter(collection, &filter);
            assert_eq!(write.get_document("q").ok(), Some(&filter));
            assert_eq!(write.get_document("u").ok(), Some(&update));
        }
    }
}

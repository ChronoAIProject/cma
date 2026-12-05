use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::account_deletion::AccountDeletionError;
use crate::resource_access::{
    CallerContext, MembershipError, OrganizationAuthority, OrganizationChoice,
};
use crate::sandbox::runtime_update_test_support;
use crate::sandbox::store::{InMemorySandboxStore, SandboxStore, WorkspaceStore};
use crate::sandbox::tests as fixtures;
use crate::{Authorization, Capability, SubjectId};

use super::*;

struct SnapshotStore {
    snapshot: Mutex<ArchiveSourceSnapshot>,
    reads: AtomicUsize,
}

#[async_trait::async_trait]
impl WorkspaceArchiveReadStore for SnapshotStore {
    async fn read_source_snapshot(
        &self,
        workspace_id: &WorkspaceId,
    ) -> Result<Option<ArchiveSourceSnapshot>, SandboxStoreError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        let snapshot = self.snapshot.lock().unwrap();
        assert_eq!(workspace_id, &snapshot.workspace.id);
        Ok(Some(ArchiveSourceSnapshot {
            sandbox: snapshot.sandbox.clone(),
            workspace: snapshot.workspace.clone(),
            worktrees: snapshot.worktrees.clone(),
        }))
    }
}

#[async_trait::async_trait]
impl OrganizationAuthority for SnapshotStore {
    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        panic!("personal archive authorization must not query organizations")
    }

    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        panic!("personal archive authorization must not query organizations")
    }
}

#[derive(Default)]
struct Standing(AtomicBool);

#[async_trait::async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        panic!("archive checks require authoritative standing")
    }

    async fn authoritative(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(self.0.load(Ordering::Relaxed))
    }
}

struct Fixture {
    service: WorkspaceArchiveSources,
    source: Arc<SnapshotStore>,
    standing: Arc<Standing>,
    workspace_id: WorkspaceId,
    caller: Caller,
    authority: OwnerSessionAuthority,
}

impl Fixture {
    async fn new(worktrees: Vec<Worktree>) -> Self {
        let mut sandbox = runtime_update_test_support::native();
        sandbox.revision = 1;
        let mut workspace = fixtures::workspace();
        workspace.sandbox_id = sandbox.id.clone();
        let worktrees = worktrees
            .into_iter()
            .map(|mut worktree| {
                worktree.sandbox_id = sandbox.id.clone();
                worktree
            })
            .collect();
        let workspace_id = workspace.id.clone();
        let caller = caller(workspace.owner.clone());
        let authority = OwnerSessionAuthority::verified_personal(caller.subject.clone());
        let store = Arc::new(InMemorySandboxStore::default());
        store.create_sandbox(sandbox.clone()).await.unwrap();
        store.create_workspace(workspace.clone()).await.unwrap();
        let source = Arc::new(SnapshotStore {
            snapshot: Mutex::new(ArchiveSourceSnapshot {
                sandbox,
                workspace,
                worktrees,
            }),
            reads: AtomicUsize::new(0),
        });
        let standing = Arc::new(Standing::default());
        let service = WorkspaceArchiveSources::new(
            Arc::new(ResourceAccessService::new(store, source.clone())),
            standing.clone(),
            source.clone(),
        );
        Self {
            service,
            source,
            standing,
            workspace_id,
            caller,
            authority,
        }
    }

    async fn capture(&self) -> Result<AuthorizedArchiveRoots, ArchiveSourceError> {
        self.service
            .capture(&self.caller, Some(&self.authority), &self.workspace_id)
            .await
    }
}

fn caller(subject: SubjectId) -> Caller {
    Caller::new(
        subject,
        Authorization::new([Capability::UseOwnSandboxes, Capability::ControlAnySandbox]),
    )
}

pub(in crate::sandbox::workspace_archive) async fn test_selection() -> AuthorizedArchiveRoots {
    Fixture::new(vec![fixtures::worktree()])
        .await
        .capture()
        .await
        .unwrap()
}

#[tokio::test]
async fn captures_ready_workspace_without_agents_or_worktrees() {
    let fixture = Fixture::new(Vec::new()).await;
    let selection = fixture.capture().await.unwrap();
    assert_eq!(selection.workspace_id(), &fixture.workspace_id);
    assert_eq!(selection.workspace_name(), "project");
    assert_eq!(selection.roots().len(), 1);
    assert_eq!(selection.roots()[0].path(), "project");
    assert!(selection.roots()[0].worktree_id().is_none());
    assert!(selection.sandbox().runtime.is_some());
    fixture
        .service
        .revalidate(&fixture.caller, Some(&fixture.authority), &selection)
        .await
        .unwrap();
}

#[tokio::test]
async fn missing_session_foreign_owner_and_deleting_account_read_no_source() {
    let fixture = Fixture::new(Vec::new()).await;
    let error = fixture
        .service
        .capture(&fixture.caller, None, &fixture.workspace_id)
        .await;
    assert!(matches!(
        error,
        Err(ArchiveSourceError::OwnerSessionRequired)
    ));
    let foreign = caller(SubjectId::new("another-owner"));
    let authority = OwnerSessionAuthority::verified_personal(foreign.subject.clone());
    let error = fixture
        .service
        .capture(&foreign, Some(&authority), &fixture.workspace_id)
        .await;
    assert!(matches!(error, Err(ArchiveSourceError::NotFound)));
    fixture.standing.0.store(true, Ordering::Relaxed);
    assert!(matches!(
        fixture.capture().await,
        Err(ArchiveSourceError::AccountDeletionInProgress)
    ));
    assert_eq!(fixture.source.reads.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn refuses_unstable_source_and_worktree_lineage() {
    let mut worktree = fixtures::worktree();
    worktree.agent_id = None;
    let fixture = Fixture::new(vec![worktree]).await;
    let captured = fixture.capture().await.unwrap();
    assert_eq!(captured.roots()[1].path(), "project/.worktrees/wt-1");
    assert!(captured.roots()[1].worktree_id().is_some());

    fixture.source.snapshot.lock().unwrap().worktrees[0].revision += 1;
    let result = fixture
        .service
        .revalidate(&fixture.caller, Some(&fixture.authority), &captured)
        .await;
    assert_eq!(result, Err(ArchiveSourceError::Changed));

    fixture.source.snapshot.lock().unwrap().worktrees[0].status = WorktreeStatus::Removing;
    assert!(matches!(
        fixture.capture().await,
        Err(ArchiveSourceError::NotReady)
    ));
    {
        let mut snapshot = fixture.source.snapshot.lock().unwrap();
        snapshot.worktrees[0].status = WorktreeStatus::Ready;
        snapshot.worktrees[0].workspace_id = WorkspaceId::generate();
    }
    assert!(matches!(
        fixture.capture().await,
        Err(ArchiveSourceError::Unavailable)
    ));
}

#[tokio::test]
async fn rejects_runtime_replacement_across_snapshots_and_worktree_overflow() {
    let fixture = Fixture::new(vec![fixtures::worktree(); MAX_ARCHIVE_WORKTREES + 1]).await;
    assert!(matches!(
        fixture.capture().await,
        Err(ArchiveSourceError::WorktreeLimit)
    ));
    {
        let mut snapshot = fixture.source.snapshot.lock().unwrap();
        snapshot.worktrees.clear();
        snapshot.sandbox.runtime.as_mut().unwrap().boot_id = Some("a".repeat(32));
    }
    assert!(matches!(
        fixture.capture().await,
        Err(ArchiveSourceError::Changed)
    ));
}

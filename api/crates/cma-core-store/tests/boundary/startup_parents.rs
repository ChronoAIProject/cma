//! A startup reads its three parents, and keeps them and its receiver until its transaction ends.
use super::{
    admission_records::{collections, Rows},
    agent_startup_claim::operation,
    mongo_peer::Peer,
    store_errors::every_store_error,
};
use cma_core_store::{
    agent_log_segments::startup_failure::claim::StartupHierarchy,
    agent_worker_transaction::startup_parents::{rules::*, *},
    guarded::GuardedWriteError,
    work_publication::FenceError,
    workspaces::workspace_document,
    worktrees::worktree_document,
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    agent_ownership::{Authority, OwnershipToken, PROTOCOL_VERSION},
    sandbox::{
        store::{AgentStartupClaim, SandboxStoreError},
        Sandbox, SandboxStatus, WorkspaceStatus, WorktreeStatus,
    },
    AgentId,
};
use mongodb::bson::{deserialize_from_bson, doc, Bson, Document};
use std::{sync::Mutex, time::Duration};
use tokio::time::Instant;

const COMMIT: &str = "0123456789012345678901234567890123456789";

/// The Sandbox row of these tests holds the whole record.
pub(super) fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    let record = row.get("record").cloned();
    let record = record.ok_or_else(|| SandboxStoreError::Corrupt("no Sandbox record".into()))?;
    deserialize_from_bson(record).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

/// A claimed startup below live parents with a resolved commit.
fn claim() -> AgentStartupClaim {
    live(operation().0)
}

/// Give this startup live parents.
pub(super) fn live(mut claim: AgentStartupClaim) -> AgentStartupClaim {
    claim.sandbox.status = SandboxStatus::Active;
    claim.workspace.status = WorkspaceStatus::Ready;
    claim.workspace.resolved_commit = Some(COMMIT.into());
    claim.worktree.status = WorktreeStatus::Creating;
    claim.workspace_fence = None;
    claim
}

pub(super) fn rows(claim: &AgentStartupClaim) -> Rows {
    let sandbox = doc! {
        "_id": claim.sandbox.id.as_str(),
        "record": record_bson(&claim.sandbox).unwrap(),
        "op_lease": {"op_fence": 6_i64},
    };
    Rows(vec![
        ("sandboxes", sandbox),
        ("workspaces", workspace_document(&claim.workspace).unwrap()),
        ("worktrees", worktree_document(&claim.worktree).unwrap()),
    ])
}

type Found = Result<Option<StartupHierarchy>, GuardedWriteError>;

/// Read the parents of this claim, for a start and for the report of a failed one.
async fn read(claim: &AgentStartupClaim, rows: Rows) -> (Found, Found, Vec<Document>) {
    let peer = rows.peer().await;
    let store = peer.store();
    let mut session = peer.client.start_session().await.unwrap();
    let start = store
        .startup_hierarchy(&claim.agent, read_sandbox, &mut session)
        .await;
    let sent = peer.sent();
    let report = store
        .read_startup_hierarchy(&claim.agent, read_sandbox, &mut session)
        .await;
    (start, report, sent)
}

fn is_found(found: &Found) -> bool {
    match found {
        Ok(found) => found.is_some(),
        Err(GuardedWriteError::Invalid(text)) => panic!("{text}"),
        Err(GuardedWriteError::Mongo(error)) => panic!("{error}"),
    }
}

fn invalid<T>(result: Result<T, GuardedWriteError>) -> String {
    match result {
        Err(GuardedWriteError::Invalid(text)) => text,
        Err(GuardedWriteError::Mongo(error)) => panic!("{error}"),
        Ok(_) => panic!("accepted"),
    }
}

#[tokio::test]
async fn an_agent_starts_only_below_its_live_parents() {
    let live = claim();
    let (start, report, sent) = read(&live, rows(&live)).await;
    assert!(is_found(&report));
    assert_eq!(collections(&sent), ["sandboxes", "workspaces", "worktrees"]);
    let first = sent[0].get_document("lsid").unwrap();
    assert!(sent
        .iter()
        .all(|read| read.get_document("lsid").unwrap() == first));
    let found = start.ok().flatten().unwrap();
    assert_eq!(found.sandbox, live.sandbox);
    assert_eq!(found.workspace, live.workspace);
    assert_eq!(found.worktree, live.worktree);
    assert_eq!(
        (found.sandbox_fence, found.workspace_fence),
        (Some(6), None)
    );

    let mut ready = live.clone();
    ready.worktree.status = WorktreeStatus::Ready;
    assert!(is_found(&read(&ready, rows(&ready)).await.0));

    let changes: [(&str, fn(&mut AgentStartupClaim)); 11] = [
        ("pausing", |claim| {
            claim.sandbox.status = SandboxStatus::Pausing
        }),
        ("no runtime", |claim| claim.sandbox.runtime = None),
        ("preparing", |claim| {
            claim.workspace.status = WorkspaceStatus::Preparing
        }),
        ("removing", |claim| {
            claim.worktree.status = WorktreeStatus::Removing
        }),
        ("failed", |claim| {
            claim.worktree.status = WorktreeStatus::Failed
        }),
        ("no Agent", |claim| claim.worktree.agent_id = None),
        ("other Agent", |claim| {
            claim.worktree.agent_id = Some(AgentId("agt_other".into()))
        }),
        ("Sandbox owner", |claim| {
            claim.sandbox.owner.0 = "other".into()
        }),
        ("Worktree owner", |claim| {
            claim.worktree.owner.0 = "other".into()
        }),
        ("Workspace of another Sandbox", |claim| {
            claim.workspace.sandbox_id.0 = "sbx_other".into()
        }),
        ("Worktree of another Workspace", |claim| {
            claim.worktree.workspace_id.0 = "wks_other".into()
        }),
    ];
    for (what, change) in changes {
        let mut changed = live.clone();
        change(&mut changed);
        let (start, report, sent) = read(&live, rows(&changed)).await;
        assert!(!is_found(&start) && !is_found(&report), "{what}");
        assert_eq!(sent.len(), 3, "{what}");
    }
    for missing in ["sandboxes", "workspaces", "worktrees"] {
        let (start, report, sent) = read(&live, rows(&live).without(missing)).await;
        assert!(!is_found(&start) && !is_found(&report), "{missing}");
        assert_eq!(sent.len(), 3);
    }
}

#[test]
fn every_parent_status_has_its_answer() {
    let claim = claim();
    let parents = |sandbox_status, workspace_status, worktree_status| StartingParents {
        agent: "agent",
        agent_owner: "owner",
        sandbox: "sandbox",
        sandbox_owner: "owner",
        sandbox_status,
        has_runtime: claim.sandbox.runtime.is_some(),
        workspace: "workspace",
        workspace_sandbox: "sandbox",
        workspace_status,
        worktree_agent: Some("agent"),
        worktree_owner: "owner",
        worktree_sandbox: "sandbox",
        worktree_workspace: "workspace",
        worktree_status,
    };
    use {SandboxStatus as S, WorkspaceStatus as W, WorktreeStatus as T};
    for status in [
        S::Provisioning,
        S::Active,
        S::Pausing,
        S::Paused,
        S::Reviving,
        S::Rotating,
        S::Retiring,
        S::Failed,
        S::Retired,
    ] {
        let live = parents_live(&parents(status, W::Ready, T::Creating));
        assert_eq!(live, status.name() == "active");
    }
    for status in [W::Preparing, W::Ready, W::Removing, W::Failed, W::Removed] {
        let live = parents_live(&parents(S::Active, status, T::Creating));
        assert_eq!(live, status.name() == "ready");
    }
    for status in [T::Creating, T::Ready, T::Failed, T::Removing, T::Removed] {
        let live = parents_live(&parents(S::Active, W::Ready, status));
        assert_eq!(live, ["creating", "ready"].contains(&status.name()));
    }
}

#[tokio::test]
async fn a_foreign_workspace_is_only_reported() {
    assert!(owned_commit("owner", "owner", true));
    assert!(!owned_commit("other", "owner", true));
    assert!(!owned_commit("owner", "owner", false));
    let live = claim();
    let changes: [fn(&mut AgentStartupClaim); 2] = [
        |claim| claim.workspace.owner.0 = "other".into(),
        |claim| claim.workspace.resolved_commit = None,
    ];
    for change in changes {
        let mut changed = live.clone();
        change(&mut changed);
        let (start, report, _) = read(&live, rows(&changed)).await;
        assert!(!is_found(&start) && is_found(&report));
    }
}

#[tokio::test]
async fn a_parent_lease_has_a_readable_fence() {
    let fence = |lease: Bson| parent_fence(&doc! {"op_lease": lease});
    assert_eq!(parent_fence(&doc! {}).ok(), Some(None));
    assert_eq!(fence(Bson::Null).ok(), Some(None));
    assert_eq!(fence(doc! {"op_fence": 7_i64}.into()).ok(), Some(Some(7)));
    assert_eq!(fence(doc! {"op_fence": 8_i32}.into()).ok(), Some(Some(8)));
    assert_eq!(fence(doc! {"op_fence": 0_i64}.into()).ok(), Some(Some(0)));
    let negative = u64::try_from(-1_i64).unwrap_err().to_string();
    assert_eq!(invalid(fence(doc! {"op_fence": -1_i64}.into())), negative);
    let unreadable = "invalid parent lifecycle lease";
    assert_eq!(invalid(fence("lease".into())), unreadable);
    // A missing fence and one of another type keep the text of the reader.
    for lease in [doc! {}, doc! {"op_fence": "7"}] {
        let text = lease.get_i32("op_fence").unwrap_err().to_string();
        assert_eq!(invalid(fence(lease.into())), text);
    }

    // The damaged first parent ends the read before the second one.
    let live = claim();
    let mut damaged = rows(&live);
    damaged.0[0].1.insert("op_lease", "lease");
    let (start, report, sent) = read(&live, damaged).await;
    assert_eq!(
        (invalid(start), invalid(report)),
        (unreadable.into(), unreadable.into())
    );
    assert_eq!(collections(&sent), ["sandboxes"]);
}

/// Pin the parents while the peer matches the first of these writes only.
async fn pin(parents: &StartupHierarchy, matching: usize) -> (bool, Vec<Document>) {
    let left = Mutex::new(matching);
    let peer = Peer::start(move |command| {
        command.contains_key("update").then(|| {
            let mut left = left.lock().unwrap();
            let matched = i32::from(*left > 0);
            *left = left.saturating_sub(1);
            doc! {"ok": 1, "n": matched, "nModified": matched}
        })
    })
    .await;
    let mut session = peer.client.start_session().await.unwrap();
    let pinned = peer
        .store()
        .pin_startup_hierarchy(parents, &mut session)
        .await;
    (pinned.ok().unwrap(), peer.sent())
}

#[tokio::test]
async fn every_parent_is_pinned_as_it_was_read() {
    let mut claim = claim();
    claim.worktree.status = WorktreeStatus::Ready;
    let parents = StartupHierarchy {
        sandbox: claim.sandbox.clone(),
        sandbox_fence: Some(6),
        workspace: claim.workspace.clone(),
        workspace_fence: None,
        worktree: claim.worktree.clone(),
    };
    let filter = |id: &str, status: &str, revision: u64, fence: Bson| {
        doc! {
            "_id": id, "owner": "owner", "status": status, "revision": revision as i64,
            "op_lease.op_fence": fence,
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
            "channel_reuse_cleanup_execution": {"$exists": false},
            "ledger_maintenance": {"$exists": false},
        }
    };
    let (sandbox, workspace, worktree) = (&claim.sandbox, &claim.workspace, &claim.worktree);
    let expected = [
        (
            "sandboxes",
            filter(
                sandbox.id.as_str(),
                "active",
                sandbox.revision,
                6_i64.into(),
            ),
        ),
        (
            "workspaces",
            filter(
                workspace.id.as_str(),
                "ready",
                workspace.revision,
                Bson::Null,
            ),
        ),
        (
            "worktrees",
            filter(worktree.id.as_str(), "ready", worktree.revision, Bson::Null),
        ),
    ];
    // The first parent that changed ends the writes.
    for matching in 0..=3 {
        let (pinned, sent) = pin(&parents, matching).await;
        assert_eq!(pinned, matching == 3);
        assert_eq!(sent.len(), 3.min(matching + 1));
        for (command, (collection, filter)) in sent.iter().zip(&expected) {
            assert_eq!(command.get_str("update").unwrap(), *collection);
            let write = command.get_array("updates").unwrap()[0].as_document();
            let write = write.unwrap();
            assert_eq!(write.get_document("q").unwrap(), filter);
            let pin = doc! {"$inc": {"agent_startup_publication_fence": 1_i64}};
            assert_eq!(write.get_document("u").unwrap(), &pin);
        }
    }
}

#[test]
fn a_claim_keeps_its_commit() {
    let claim = claim();
    let held = |change: fn(&mut StartupHierarchy)| {
        let mut parents = StartupHierarchy {
            sandbox: claim.sandbox.clone(),
            sandbox_fence: claim.sandbox_fence,
            workspace: claim.workspace.clone(),
            workspace_fence: claim.workspace_fence,
            worktree: claim.worktree.clone(),
        };
        change(&mut parents);
        same_startup_parents(&parents, &claim)
    };
    assert!(held(|_| {}));
    assert!(!held(|parents| parents.workspace.resolved_commit = None));
    assert!(!held(|parents| {
        parents.workspace.resolved_commit = Some("f".repeat(40))
    }));
    assert!(!held(|parents| parents.sandbox_fence = Some(7)));
    assert!(parents_unchanged(true, None, None));
    assert!(!parents_unchanged(true, None, Some("a")));
    assert!(!parents_unchanged(false, Some("a"), Some("a")));
}

type Answer = fn() -> Result<bool, GuardedWriteError>;

/// What the owner row of the application answers, and which tokens it was asked for.
struct Owners {
    answer: Answer,
    asked: Mutex<Vec<OwnershipToken>>,
    /// Lost while the owner row is written.
    lost: Option<std::sync::Arc<Authority>>,
}

const FENCE: FenceOwner<Owners> = |owners, token, _| {
    Box::pin(async move {
        owners.asked.lock().unwrap().push(token.clone());
        if let Some(authority) = &owners.lost {
            authority.revoke();
        }
        (owners.answer)()
    })
};

pub(super) fn token() -> OwnershipToken {
    OwnershipToken {
        agent_id: AgentId("agent".into()),
        instance_id: "member".into(),
        epoch: 4,
        protocol: PROTOCOL_VERSION,
    }
}

const ASKED: NamedReceiver<'static> = NamedReceiver {
    agent: "agent",
    member: "member",
    epoch: Some(4),
};

#[tokio::test]
async fn only_the_served_receiver_starts() {
    let peer = Peer::start(|_| None).await;
    let mut session = peer.client.start_session().await.unwrap();
    let owners = |answer: Answer| Owners {
        answer,
        asked: Mutex::default(),
        lost: None,
    };
    let authority = |token| Authority::new(token, Instant::now() + Duration::from_secs(60));
    let accepts = || Ok(true);

    // Without owned Agents a startup names no epoch, and nothing is written.
    let none = owners(accepts);
    let without = NamedReceiver {
        epoch: None,
        ..ASKED
    };
    for (asked, expected) in [(without, true), (ASKED, false)] {
        let fenced = fence_startup_receiver(&none, None, asked, &mut session).await;
        assert_eq!(fenced.ok(), Some(expected));
    }
    // Outside of an execution no receiver is served.
    let fenced = fence_startup_receiver(&none, Some(FENCE), ASKED, &mut session).await;
    assert_eq!(fenced.ok(), Some(false));
    assert!(none.asked.lock().unwrap().is_empty());

    let changed: [(NamedReceiver<'_>, OwnershipToken); 6] = [
        (
            NamedReceiver {
                agent: "other",
                ..ASKED
            },
            token(),
        ),
        (
            NamedReceiver {
                member: "other",
                ..ASKED
            },
            token(),
        ),
        (
            NamedReceiver {
                epoch: Some(5),
                ..ASKED
            },
            token(),
        ),
        (without, token()),
        (
            ASKED,
            OwnershipToken {
                epoch: 3,
                ..token()
            },
        ),
        (
            ASKED,
            OwnershipToken {
                protocol: PROTOCOL_VERSION + 1,
                ..token()
            },
        ),
    ];
    for (asked, token) in changed {
        let refused = fence_startup_receiver(&none, Some(FENCE), asked, &mut session);
        let refused = authority(token).run(refused).await.unwrap();
        assert_eq!(refused.ok(), Some(false), "{asked:?}");
    }
    assert!(none.asked.lock().unwrap().is_empty());

    let answers: [(Answer, Option<bool>); 3] = [
        (accepts, Some(true)),
        (|| Ok(false), Some(false)),
        (|| Err(GuardedWriteError::Invalid("owner row".into())), None),
    ];
    for (answer, expected) in answers {
        let owners = owners(answer);
        let fenced = fence_startup_receiver(&owners, Some(FENCE), ASKED, &mut session);
        let fenced = authority(token()).run(fenced).await.unwrap();
        match expected {
            Some(expected) => assert_eq!(fenced.ok(), Some(expected)),
            None => assert_eq!(invalid(fenced), "owner row"),
        }
        assert_eq!(*owners.asked.lock().unwrap(), [token()]);
    }
    assert!(peer.sent().is_empty());
}

#[test]
fn only_a_conflict_names_another_owner() {
    assert!(owner_named(Ok(())).unwrap());
    for (_, error) in every_store_error() {
        let conflict = matches!(error, SandboxStoreError::Conflict);
        let text = error.to_string();
        match owner_named(Err(FenceError::Domain(error))) {
            Ok(named) => assert!(conflict && !named, "{text}"),
            Err(GuardedWriteError::Invalid(reason)) => assert!(!conflict && reason == text),
            Err(other) => panic!("{other:?}"),
        }
    }
    let driver = FenceError::Driver(mongodb::error::Error::custom("owner row"));
    assert!(matches!(
        owner_named(Err(driver)),
        Err(GuardedWriteError::Mongo(_))
    ));
}

#[tokio::test]
async fn an_authority_lost_during_its_fence_starts_nothing() {
    let peer = Peer::start(|_| None).await;
    let mut session = peer.client.start_session().await.unwrap();
    let authority = Authority::new(token(), Instant::now() + Duration::from_secs(60));
    let owners = Owners {
        answer: || Ok(true),
        asked: Mutex::default(),
        lost: Some(authority.clone()),
    };
    // The execution reports the loss as well, so the answer of the fence itself is kept here.
    let mut answered = None;
    let execution = authority.run(async {
        let fenced = fence_startup_receiver(&owners, Some(FENCE), ASKED, &mut session);
        answered = fenced.await.ok();
    });
    assert!(execution.await.is_err());
    assert_eq!(answered, Some(false));
    assert_eq!(*owners.asked.lock().unwrap(), [token()]);
}

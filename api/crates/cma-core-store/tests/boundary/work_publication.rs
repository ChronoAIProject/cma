use cma_core_store::work_publication::{rules::*, *};
use layer2_core::profiles::{WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot};
use layer2_core::sandbox::store::{ClaimedWork, SandboxStoreError, WorkAuthority, WorkLeaseGrant};
use layer2_core::sandbox::{
    Sandbox, Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorkspaceWorkLease,
    WorkspaceWorkState,
};
use layer2_core::{SandboxId, SubjectId, WorkspaceId, WorkspaceProfileId};
use mongodb::bson::{doc, Bson, Document};
use tokio::time::Instant;

use crate::legacy_receipts::sandbox as retired_sandbox;

const NOW: &str = "2026-11-14T00:00:00Z";
const UNTIL: &str = "2026-11-14T00:00:15Z";

fn custody<'a>(owner: &'a str, lease: Option<(&'a str, u64)>) -> WorkspaceCustody<'a> {
    WorkspaceCustody {
        id: "wks_a",
        owner,
        sandbox: "sbx_a",
        status: "ready",
        lease,
    }
}

#[test]
fn publication_rules_bind_claims_retries_and_fences() {
    let claimed = custody("owner", Some(("member", 2)));
    assert!(workspace_custody_is_claimed(claimed, claimed));
    for observed in [
        custody("other", Some(("member", 2))),
        custody("owner", Some(("other", 2))),
        custody("owner", Some(("member", 3))),
        custody("owner", None),
    ] {
        assert!(!workspace_custody_is_claimed(claimed, observed));
    }
    assert!(!workspace_custody_is_claimed(
        custody("owner", None),
        custody("owner", None)
    ));

    assert!(write_is_retried(3, 5, true));
    for (attempt, attempts, aborted) in [(4, 5, true), (0, 5, false), (0, 0, true)] {
        assert!(!write_is_retried(attempt, attempts, aborted));
    }

    let sandbox = ClaimedRow::Sandbox("row");
    let workspace = ClaimedRow::Workspace("row");
    assert_eq!(
        claimed_collection("sandboxes"),
        Some(ClaimedCollection::Sandboxes)
    );
    assert_eq!(
        claimed_collection("workspaces"),
        Some(ClaimedCollection::Workspaces)
    );
    assert_eq!(claimed_collection("agents"), None);
    for (claim, own, other) in [
        (
            sandbox,
            ClaimedCollection::Sandboxes,
            ClaimedCollection::Workspaces,
        ),
        (
            workspace,
            ClaimedCollection::Workspaces,
            ClaimedCollection::Sandboxes,
        ),
    ] {
        assert!(claim_applies(claim, own, "row"));
        assert!(!claim_applies(claim, own, "another"));
        assert!(!claim_applies(claim, other, "row"));
        assert_eq!(collection_claim(claim, Some(own)), Some("row"));
        assert_eq!(collection_claim(claim, Some(other)), None);
        assert_eq!(collection_claim(claim, None), None);
    }

    assert!(sandbox_write_carries_the_fence(1, Some(sandbox), "row"));
    assert!(!sandbox_write_carries_the_fence(2, Some(sandbox), "row"));
    assert!(!sandbox_write_carries_the_fence(
        1,
        Some(sandbox),
        "another"
    ));
    assert!(!sandbox_write_carries_the_fence(1, Some(workspace), "row"));
    assert!(!sandbox_write_carries_the_fence(0, None, "row"));

    let covered = |claims, claimed, parent, renewed| {
        let renewal = RenewalClaim {
            claims,
            claimed,
            parent,
            renewed,
        };
        renewal_is_covered(&renewal, <u64 as PartialEq>::eq)
    };
    assert!(covered(1, Some(&4), Some(&"parent"), &4));
    for (claims, claimed, parent, renewed) in [
        (2, Some(&4), Some(&"parent"), &4),
        (1, None, Some(&"parent"), &4),
        (1, Some(&4), None, &4),
        (1, Some(&4), Some(&"parent"), &5),
        (0, None, None, &4),
    ] {
        assert!(!covered(claims, claimed, parent, renewed));
    }
}

#[test]
fn a_driver_failure_is_hidden_from_the_domain() {
    let driver = mongodb::error::Error::custom("driver detail");
    assert_eq!(
        FenceError::from(SandboxStoreError::Conflict).into_domain(),
        SandboxStoreError::Conflict
    );
    assert_eq!(
        FenceError::from(driver).into_domain(),
        SandboxStoreError::Unavailable("work authority fence unavailable".into())
    );
}

fn workspace_row(sandbox: &Sandbox) -> Workspace {
    let mut work = WorkspaceWorkState::new(NOW.into());
    work.next_fence = 2;
    work.lease = Some(WorkspaceWorkLease {
        holder: "member".into(),
        fence: 1,
        expires_at: UNTIL.into(),
    });
    Workspace {
        id: WorkspaceId("wks_a".into()),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_a".into()),
            revision: 1,
            digest: "a".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Preparing,
        work,
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: None,
        failed: None,
        removed_at: None,
        revision: 2,
    }
}

/// Run one check while the authority is current.
async fn under(authority: WorkAuthority, check: impl FnOnce()) {
    let work = async {
        check();
        Ok(())
    };
    let renew = || async { WorkLeaseGrant::new(UNTIL.into(), 15_000).map(Some) };
    assert_eq!(authority.run(work, renew).await, Ok(()));
}

fn conditions(filter: &Document) -> &Vec<Bson> {
    filter.get_array("$and").unwrap()
}

#[test]
fn a_held_claim_keeps_its_exact_document() {
    let row = workspace_row(&retired_sandbox("sbx_a"));
    let owner = row.owner.as_str();
    let date = doc! {"$convert":{"input":"$work_lease_expires_at","to":"date","onError":Bson::Null,"onNull":Bson::Null}};
    let claim = cma_core_store::work_claim_authority::workspace_claim(&row).unwrap();
    assert_eq!(
        conditions(&claim)[0],
        Bson::Document(doc! {
            "_id":"wks_a","owner":owner,"record.owner":owner,"work_pending":true,
            "record.status":"preparing","record.work.lease.holder":"member",
            "record.work.lease.fence":1_i64,
            "record.lifecycle.checkpoint_capture":Bson::Null,
            "$nor":[{"record.lifecycle.retirement_archive.verified":{"$type":"null"}}],
            "channel_reuse_cleanup_execution":{"$exists":false},
            "owned_workspace_cleanup_admission_v1":{"$exists":false},
            "work_lease_expires_at":{"$regex":r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$"},
            "$expr":{"$and":[
                {"$eq":["$record.work.lease.holder",{"$literal":"member"}]},
                {"$eq":["$record.work.lease.fence",1_i64]},
                {"$in":[{"$type":"$record.work.lease.fence"},["int","long"]]},
                {"$eq":["$record.status",{"$literal":"preparing"}]},
                {"$eq":["$owner",{"$literal":owner}]},
                {"$eq":["$record.owner",{"$literal":owner}]},
                {"$eq":["$work_lease_expires_at","$record.work.lease.expires_at"]},
                {"$ne":[date.clone(),Bson::Null]},{"$gt":[date,"$$NOW"]},
            ]},
        })
    );
}

#[tokio::test(start_paused = true)]
async fn a_workspace_claim_binds_its_row_its_parent_and_nothing_else() {
    let parent_row = retired_sandbox("sbx_a");
    let row = workspace_row(&parent_row);
    assert_eq!(workspace_deadline(&row), Ok(None));
    assert_eq!(renewal_parent_is_covered(&row), Ok(false));

    let authority = || {
        WorkAuthority::new(
            ClaimedWork::Workspace(Box::new(row.clone())),
            Instant::now(),
        )
    };
    under(authority().with_parent(parent_row).unwrap(), || {
        let filter = || doc! {"revision": 2_i64};
        let own = workspace(filter(), "wks_a").unwrap();
        assert_eq!(conditions(&own).len(), 2);
        assert_eq!(conditions(&own)[0], Bson::Document(filter()));
        assert_eq!(workspace(filter(), "wks_b"), Ok(filter()));

        let bound = parent(filter(), "sbx_a").unwrap();
        let fields = conditions(&bound)[1].as_document().unwrap();
        assert_eq!(fields.get_str("_id").ok(), Some("sbx_a"));
        assert_eq!(fields.get("op_lease"), Some(&Bson::Null));
        assert_eq!(
            fields.get_i64("record.credential.key_generation").ok(),
            Some(1)
        );
        assert_eq!(parent(filter(), "sbx_b"), Ok(filter()));
        // The claimed Workspace does not turn into a claim of its Sandbox.
        let free = sandbox(filter(), "sbx_a").unwrap();
        assert_eq!(
            free,
            doc! {"revision": 2_i64, "ledger_maintenance": {"$exists": false}}
        );
        assert_eq!(folded_sandbox_fence("sbx_a"), Ok(None));

        assert!(workspace_deadline(&row).unwrap().is_some());
        assert_eq!(renewal_parent_is_covered(&row), Ok(true));
        let mut changed = row.clone();
        changed.revision += 1;
        assert!(workspace_deadline(&changed).unwrap().is_some());
        assert_eq!(renewal_parent_is_covered(&changed), Ok(false));
        changed.owner = SubjectId("other".into());
        assert_eq!(workspace_deadline(&changed), Ok(None));
    })
    .await;
    under(authority(), || {
        assert_eq!(renewal_parent_is_covered(&row), Ok(false));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn every_claim_of_nested_work_bounds_a_workspace_write() {
    let parent_row = retired_sandbox("sbx_a");
    let row = workspace_row(&parent_row);
    let mut other = row.clone();
    other.id = WorkspaceId("wks_b".into());
    let start = Instant::now();
    let later = start + std::time::Duration::from_secs(5);
    let until = start + std::time::Duration::from_secs(15);
    let claim =
        |row: &Workspace, at| WorkAuthority::new(ClaimedWork::Workspace(Box::new(row.clone())), at);
    for (outer, inner) in [
        (claim(&row, start), claim(&other, later)),
        (claim(&row, later), claim(&other, start)),
        (claim(&other, start), claim(&row, later)),
        (claim(&other, later), claim(&row, start)),
    ] {
        let renew = || async { WorkLeaseGrant::new(UNTIL.into(), 15_000).map(Some) };
        let work = async {
            under(inner, || {
                assert_eq!(workspace_deadline(&row), Ok(Some(until)));
                let mut free = row.clone();
                free.id = WorkspaceId("wks_c".into());
                assert_eq!(workspace_deadline(&free), Ok(None));
            })
            .await;
            Ok(())
        };
        assert_eq!(outer.run(work, renew).await, Ok(()));
    }
}

#[tokio::test(start_paused = true)]
async fn only_the_claimed_sandbox_write_carries_the_fence() {
    let mut row = retired_sandbox("sbx_a");
    row.work.ready_at = NOW.into();
    row.work.claim("member".into(), NOW, UNTIL.into()).unwrap();
    assert_eq!(folded_sandbox_fence("sbx_a"), Ok(None));
    let claimed = ClaimedWork::Sandbox(Box::new(row));
    under(WorkAuthority::new(claimed, Instant::now()), || {
        let fence = folded_sandbox_fence("sbx_a").unwrap().unwrap();
        let conditions = conditions(&fence);
        assert_eq!(conditions.len(), 2);
        assert_eq!(
            conditions[1]
                .as_document()
                .unwrap()
                .get_array("$or")
                .unwrap(),
            &vec![
                Bson::Document(doc! {"work_publication_fence": {"$exists": false}}),
                Bson::Document(doc! {"work_publication_fence": {"$type": "long", "$lt": i64::MAX}}),
            ]
        );
        assert_eq!(folded_sandbox_fence("sbx_b"), Ok(None));
        assert_eq!(folded_sandbox_fence(&SandboxId("wks_a".into()).0), Ok(None));
        assert_eq!(
            sandbox(doc! {}, "sbx_a")
                .unwrap()
                .get_array("$and")
                .unwrap()
                .len(),
            2
        );
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_driver_refusal_that_is_not_an_abort_is_reported_once() {
    let mut calls = 0;
    let result = retry_workspace_write(
        Some(Instant::now() + std::time::Duration::from_secs(15)),
        "test",
        || {
            calls += 1;
            async {
                Err::<(), _>(mongodb::error::Error::custom(SandboxStoreError::NotFound).into())
            }
        },
    )
    .await;
    assert_eq!((result, calls), (Err(SandboxStoreError::NotFound), 1));
}

#[tokio::test(start_paused = true)]
async fn an_unrenderable_sandbox_claim_cannot_fall_back_to_an_unfolded_write() {
    let mut row = retired_sandbox("sbx_a");
    row.work.ready_at = NOW.into();
    row.work.claim("member".into(), NOW, UNTIL.into()).unwrap();
    row.work.lease.as_mut().unwrap().fence = u64::MAX;
    let claimed = ClaimedWork::Sandbox(Box::new(row));
    under(WorkAuthority::new(claimed, Instant::now()), || {
        assert_eq!(folded_sandbox_fence("sbx_b"), Ok(None));
        assert_eq!(
            folded_sandbox_fence("sbx_a"),
            Err(SandboxStoreError::Conflict)
        );
    })
    .await;
}

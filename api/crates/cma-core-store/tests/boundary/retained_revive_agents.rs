use std::collections::VecDeque;

use cma_core_store::retained_revive_agents::{
    paused_agent_query, retained_agent_overflow_query, retained_agent_page_complete,
    retained_agent_page_order, retained_agent_settlement_marker, retained_agents,
    rules::{
        paused_agent_lineage_matches, revive_agent_query_limit, revive_agent_slot_available,
        PausedAgentLineage, SettlementLease, SettlementOperation, SettlementRequest,
    },
    try_retained_agents, verify_pause_profile_roster, RetainedAgentPublication,
    RetainedAgentReadScope, RetainedReviveAgentReadError,
};
use layer2_core::{sandbox::store::SandboxStoreError, SandboxId, SubjectId};
use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
    Client, Collection,
};

#[test]
fn paused_revive_agent_boundary_keeps_limit_and_lineage() {
    assert_eq!(
        paused_agent_query("retained"),
        (
            doc! {"sandbox_id": "retained", "status": "paused"},
            doc! {"_id": 1},
            257,
        )
    );
    assert_eq!(revive_agent_query_limit(0), 1);
    assert_eq!(revive_agent_query_limit(u32::MAX), 4_294_967_296);
    assert!(revive_agent_slot_available(255, 256));
    assert!(!revive_agent_slot_available(256, 256));
    assert!(!revive_agent_slot_available(0, 0));
    for (sandbox, owner, status, accepted) in [
        ("retained", "owner", "paused", true),
        ("other", "owner", "paused", false),
        ("retained", "other", "paused", false),
        ("retained", "owner", "ready", false),
        ("retained", "owner", "Paused", false),
    ] {
        let agent = PausedAgentLineage {
            sandbox_id: sandbox,
            owner,
            status,
        };
        assert_eq!(
            paused_agent_lineage_matches(&agent, "retained", "owner"),
            accepted,
        );
    }
}

#[test]
fn retained_ready_agent_settlement_encodes_only_authorized_child() {
    let mut child = SettlementLease {
        operation: SettlementOperation {
            id: "park",
            kind: 1,
        },
        fence: 18,
    };
    let mut request = SettlementRequest {
        operation: SettlementOperation {
            id: "revive",
            kind: 2,
        },
        predecessor: Some(SettlementOperation {
            id: "park",
            kind: 1,
        }),
    };
    assert_eq!(
        retained_agent_settlement_marker("paused", "ready", Some(&child), Some(&request), 25)
            .unwrap(),
        Some(doc! {"operation_id": "park", "op_fence": 18_i64, "observation_generation": 25_i64}),
    );
    request.predecessor = Some(SettlementOperation {
        id: "park",
        kind: 3,
    });
    assert!(matches!(
        retained_agent_settlement_marker("paused", "ready", Some(&child), Some(&request), 25),
        Err(SandboxStoreError::Conflict),
    ));
    assert!(matches!(
        retained_agent_settlement_marker("paused", "ready", None, Some(&request), 25),
        Err(SandboxStoreError::Conflict),
    ));
    assert!(
        retained_agent_settlement_marker("paused", "ready", Some(&child), None, 25)
            .unwrap()
            .is_none()
    );
    assert!(
        retained_agent_settlement_marker("paused", "paused", None, Some(&request), 25)
            .unwrap()
            .is_none()
    );

    request.operation = SettlementOperation {
        id: "park",
        kind: 1,
    };
    child.fence = 0;
    assert!(matches!(
        retained_agent_settlement_marker("paused", "ready", Some(&child), Some(&request), 25),
        Err(SandboxStoreError::Conflict),
    ));
    child.fence = 18;
    assert!(matches!(
        retained_agent_settlement_marker("paused", "ready", Some(&child), Some(&request), u64::MAX),
        Err(SandboxStoreError::Corrupt(message)) if message == "Agent revision exceeds the BSON integer range",
    ));
    child.fence = u64::MAX;
    assert!(matches!(
        retained_agent_settlement_marker("paused", "ready", Some(&child), Some(&request), u64::MAX),
        Err(SandboxStoreError::Corrupt(message)) if message == "Agent fence exceeds the BSON integer range",
    ));
}

#[test]
fn retained_agent_page_validates_ids_before_probing_overflow() {
    assert_eq!(retained_agent_page_order(), (doc! {"_id": 1}, 256));
    let filter = doc! {"sandbox_id": "retained", "status": "paused"};
    let valid = doc! {"_id": "agent-a"};
    let malformed = doc! {"_id": 1};
    assert!(
        retained_agent_overflow_query(std::slice::from_ref(&valid), filter.clone())
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        retained_agent_overflow_query(std::slice::from_ref(&malformed), filter.clone()),
        Err(SandboxStoreError::Corrupt(_)),
    ));

    let ids: Vec<_> = (0..256).map(|index| format!("agent-{index:03}")).collect();
    let page: Vec<_> = ids.iter().map(|id| doc! {"_id": id.as_str()}).collect();
    assert_eq!(
        retained_agent_overflow_query(&page, filter.clone()).unwrap(),
        Some((
            doc! {"$and": [filter, doc! {"_id": {"$nin": ids}}]},
            doc! {"_id": 1},
        )),
    );
    assert!(retained_agent_page_complete(None).unwrap());
    assert!(!retained_agent_page_complete(Some(&valid)).unwrap());
    assert!(matches!(
        retained_agent_page_complete(Some(&malformed)),
        Err(SandboxStoreError::Corrupt(_)),
    ));
}

struct ExpectedPage {
    collection: &'static str,
    filter: Document,
    limit: u32,
    rows: Vec<Document>,
}

#[test]
fn retained_publication_preserves_effect_and_attachment() {
    use cma_core_store::retained_revive_agents::rules::AgentPublication::{
        PauseAdmission, PauseCancellation, Revive, UpdateAdmission, UpdateRollback, UpdateTarget,
    };

    let attachment = doc! {"version": 1_i64};
    let publications: [(RetainedAgentPublication<'_>, _, _); 6] = [
        (PauseAdmission, "pause.park_agent", None),
        (PauseCancellation, "pause.restore_agent", None),
        (UpdateAdmission, "update.park_agent", None),
        (
            Revive(Some(&attachment), "revive", None),
            "revive.publish_agent",
            Some(Some(&attachment)),
        ),
        (
            UpdateTarget(None, "update"),
            "update.publish_target_agent",
            Some(None),
        ),
        (
            UpdateRollback(Some(&attachment), "update"),
            "update.publish_rollback_agent",
            Some(Some(&attachment)),
        ),
    ];
    for (publication, effect, expected) in publications {
        assert_eq!(publication.effect(), effect);
        assert_eq!(publication.attachment(), expected);
    }
}

struct ScopedReads {
    pages: VecDeque<ExpectedPage>,
    overflow: Option<Document>,
}

impl RetainedAgentReadScope for ScopedReads {
    async fn read_page(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        sort: Document,
        limit: u32,
    ) -> mongodb::error::Result<Vec<Document>> {
        let expected = self.pages.pop_front().expect("unexpected page read");
        assert_eq!(collection.name(), expected.collection);
        assert_eq!(filter, expected.filter);
        assert_eq!(sort, doc! {"_id": 1});
        assert_eq!(limit, expected.limit);
        Ok(expected.rows)
    }

    async fn read_projected(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        projection: Document,
    ) -> mongodb::error::Result<Option<Document>> {
        assert_eq!(collection.name(), "agents");
        assert_eq!(projection, doc! {"_id": 1});
        assert_eq!(
            filter,
            self.overflow.take().expect("unexpected overflow read")
        );
        Ok(Some(doc! {"_id": "extra"}))
    }
}

#[tokio::test]
async fn retained_agent_scoped_reads_keep_query_order() {
    let database = Client::with_options(ClientOptions::default())
        .unwrap()
        .database("retained_fixture");
    let agents = database.collection("agents");
    let workspaces = database.collection("workspaces");
    let filter = doc! {"sandbox_id": "retained"};
    let ids: Vec<_> = (0..256).map(|id| format!("agent-{id:03}")).collect();
    let mut scope = ScopedReads {
        pages: VecDeque::from([
            ExpectedPage {
                collection: "agents",
                filter: filter.clone(),
                limit: 256,
                rows: vec![doc! {"_id": 1}],
            },
            ExpectedPage {
                collection: "agents",
                filter: filter.clone(),
                limit: 256,
                rows: ids.iter().map(|id| doc! {"_id": id.as_str()}).collect(),
            },
            ExpectedPage {
                collection: "workspaces",
                filter: doc! {"sandbox_id": "retained", "status": "ready"},
                limit: 32,
                rows: Vec::new(),
            },
        ]),
        overflow: None,
    };
    assert!(matches!(
        try_retained_agents(&mut scope, &agents, filter.clone()).await,
        Err(RetainedReviveAgentReadError::Domain(
            SandboxStoreError::Corrupt(_)
        )),
    ));
    scope.overflow = Some(doc! {"$and": [filter.clone(), doc! {"_id": {"$nin": ids}}]});
    assert!(matches!(
        retained_agents(&mut scope, &agents, filter).await,
        Err(RetainedReviveAgentReadError::Domain(SandboxStoreError::Corrupt(message)))
            if message == "too many Agents for a retained Sandbox operation",
    ));
    assert!(scope.overflow.is_none());

    verify_pause_profile_roster(
        &mut scope,
        &workspaces,
        &agents,
        &SandboxId("retained".into()),
        &SubjectId::new("owner"),
        |_| panic!("an empty workspace page needs no decoder"),
        |_| panic!("an empty workspace page needs no Agent read"),
    )
    .await
    .unwrap();
    assert!(scope.pages.is_empty());
}

fn ready_workspace() -> layer2_core::sandbox::Workspace {
    use layer2_core::profiles::{
        WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
    };
    use layer2_core::sandbox::{
        WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorkspaceWorkState,
    };
    use layer2_core::{SandboxId, SubjectId, WorkspaceId, WorkspaceProfileId};

    let now = "2026-12-31T00:00:00Z".to_owned();
    layer2_core::sandbox::Workspace {
        id: WorkspaceId("wks_fixture".into()),
        sandbox_id: SandboxId("sbx_lifecycle".into()),
        owner: SubjectId::new("owner"),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_fixture".into()),
            revision: 2,
            digest: "b".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "fixture".into(),
                },
                name: "fixture".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "fixture".into(),
        path: "/home/cma/fixture".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(now.clone()),
        next_worktree_number: 2,
        created_at: now.clone(),
        ready_at: Some(now),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

#[tokio::test]
async fn a_pause_roster_refuses_a_foreign_or_unfinished_workspace() {
    use layer2_core::profiles::AgentProfileRef;
    use layer2_core::{AgentProfileId, SandboxId, SubjectId};

    let database = Client::with_options(ClientOptions::default())
        .unwrap()
        .database("retained_fixture");
    let page = |collection, filter, rows| ExpectedPage {
        collection,
        filter,
        limit: 32,
        rows,
    };
    let own = ready_workspace();
    let mut pinned = own.clone();
    pinned.profile.content.agent_profiles =
        vec![AgentProfileRef::new(AgentProfileId("agp_first".into()), 2)];
    let slots = doc! {
        "sandbox_id": "sbx_lifecycle",
        "workspace_id": "wks_fixture",
        "owner": "owner",
        "creation_key": {"$regex": "^(workspace-profile|trigger-profile):"},
    };
    let check = async |sandbox: &str, owner: &str, stored, agent_pages: Vec<ExpectedPage>| {
        let mut scope = ScopedReads {
            pages: VecDeque::from([page(
                "workspaces",
                doc! {"sandbox_id": sandbox, "status": "ready"},
                vec![doc! {"_id": "wks_fixture"}],
            )]),
            overflow: None,
        };
        scope.pages.extend(agent_pages);
        let result = verify_pause_profile_roster(
            &mut scope,
            &database.collection("workspaces"),
            &database.collection("agents"),
            &SandboxId(sandbox.into()),
            &SubjectId(owner.into()),
            |_| Ok(Clone::clone(stored)),
            |_| panic!("no Agent row was stored"),
        )
        .await;
        assert!(scope.pages.is_empty());
        result
    };
    assert!(check("sbx_lifecycle", "owner", &own, vec![]).await.is_ok());
    for (sandbox, owner) in [("other", "owner"), ("sbx_lifecycle", "other")] {
        assert!(matches!(
            check(sandbox, owner, &own, vec![]).await,
            Err(RetainedReviveAgentReadError::Domain(
                SandboxStoreError::Corrupt(_)
            ))
        ));
    }
    // The last page ends the search for the Agent that the profile still needs.
    assert!(matches!(
        check(
            "sbx_lifecycle",
            "owner",
            &pinned,
            vec![page("agents", slots, vec![])],
        )
        .await,
        Err(RetainedReviveAgentReadError::Domain(
            SandboxStoreError::Conflict
        ))
    ));
}

#[test]
fn a_short_roster_page_cannot_leave_a_profile_waiting() {
    use cma_core_store::retained_revive_agents::rules::{roster_step, RosterStep};

    for rows in [0, 31, 32] {
        assert_eq!(roster_step(false, rows, 32), RosterStep::Complete);
    }
    assert_eq!(roster_step(true, 0, 32), RosterStep::Conflict);
    assert_eq!(roster_step(true, 31, 32), RosterStep::Conflict);
    assert_eq!(roster_step(true, 32, 32), RosterStep::ReadNext);
}

#[test]
fn retained_revive_source_authority_checks_original_binding() {
    use cma_core_store::sandbox_custody_validation::{
        allows_retained_revive_credential, ReviveCredentialCheck,
    };
    use std::cell::RefCell;

    let observed = RefCell::new(Vec::new());
    assert!(!allows_retained_revive_credential(
        ("sbx-local", "owner"),
        ("sbx-local", "owner"),
        |check| {
            let (name, pass) = match check {
                ReviveCredentialCheck::SourceIdentity => ("source identity", true),
                ReviveCredentialCheck::AuthorityIdentity => ("authority identity", true),
                ReviveCredentialCheck::SourceMaterial => ("source material", true),
                ReviveCredentialCheck::Connection => ("connection", false),
                ReviveCredentialCheck::NextAuthority => ("next authority", true),
            };
            observed.borrow_mut().push(name);
            pass
        },
    ));
    assert_eq!(
        observed.into_inner(),
        ["source identity", "authority identity", "source material", "connection"]
    );
    assert!(!allows_retained_revive_credential(
        ("sbx-foreign", "owner"),
        ("sbx-local", "owner"),
        |_| panic!("foreign material must be refused before reading credential evidence"),
    ));
}

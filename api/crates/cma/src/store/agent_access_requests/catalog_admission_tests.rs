use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

use layer2_core::profiles::authoring::AuthoringCredential;
use layer2_core::sandbox::agent_access::AgentAccessStatus;
use layer2_core::sandbox::agent_access_catalog::{
    CatalogBinding, CatalogLookup, RequestableCatalog, RequestableCatalogSource, RequestableService,
};
use layer2_core::sandbox::agent_access_tool::AgentAccessToolAdmission;
use layer2_core::sandbox::store::{AgentLogStore, AgentProvenanceStore, SandboxStore};
use layer2_core::sandbox::{AgentLogKind, SandboxPolicy};
use serde_json::json;

use super::*;
use crate::agent_access::AgentAccessService;

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct PreSequenceRecord {
    #[serde(default)]
    scope_mode: AgentAccessScopeMode,
    expected_scope_revision: Option<u64>,
    catalog_bindings: Option<Vec<CatalogBinding>>,
    id: String,
    requester: AgentAccessRequester,
    proposal: AgentAccessProposal,
    body_sha256: String,
    phase: AgentAccessPhase,
    decision: Option<AgentAccessDecision>,
    lease: Option<AgentAccessLease>,
    progress: AgentAccessProgress,
    approved_at: Option<String>,
    retry_at: i64,
    created_at: String,
    updated_at: String,
    revision: u64,
    error: Option<String>,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn disabled_catalog_admission_writes_bson_the_previous_reader_can_decode() {
    let (client, database, store, fixture) = tests::approved_fixture().await;
    let requester = fixture.requester;
    let (access, source) = catalog_access(store.clone(), &requester, false);
    store
        .append_agent_log(
            &requester.agent_id,
            layer2_core::now_rfc3339(),
            AgentLogKind::AgentMessage {
                content: "The inventory is complete.".into(),
            },
        )
        .await
        .unwrap();
    let admitted = access
        .request(
            requester,
            AgentAccessProposal {
                request_key: "inventory-access".into(),
                retry_of: None,
                services: vec!["formalization".into()],
                reason: "Submit the reviewed inventory".into(),
            },
        )
        .await
        .unwrap();
    let raw = store
        .agent_access_requests
        .find_one(doc! {"_id": &admitted.id})
        .await
        .unwrap()
        .unwrap();
    let record = raw.get_document("record").unwrap().clone();
    assert!(!record.contains_key("conversation_sequence"));
    let previous = mongodb::bson::deserialize_from_document::<PreSequenceRecord>(record).unwrap();
    assert_eq!(previous.id, admitted.id);
    assert_eq!(previous.phase, AgentAccessPhase::Pending);
    assert_eq!(admitted.conversation_sequence, None);
    assert_eq!(source.reads.load(Ordering::Relaxed), 0);
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_access_request_keeps_its_position_between_same_second_events() {
    let (client, database, store, fixture) = tests::approved_fixture().await;
    let requester = fixture.requester;
    let (access, _) = catalog_access(store.clone(), &requester, true);
    let agent = &requester.agent_id;
    let second = "2026-01-01T00:00:00Z";
    let before = store
        .append_agent_log(
            agent,
            second.into(),
            AgentLogKind::AgentMessage {
                content: "The inventory is complete.".into(),
            },
        )
        .await
        .unwrap();
    let proposal = AgentAccessProposal {
        request_key: "inventory-access".into(),
        retry_of: None,
        services: vec!["formalization".into()],
        reason: "Submit the reviewed inventory".into(),
    };
    let admitted = access
        .request(requester.clone(), proposal.clone())
        .await
        .unwrap();
    let after = store
        .append_agent_log(
            agent,
            second.into(),
            AgentLogKind::AgentMessage {
                content: "The review round is ready.".into(),
            },
        )
        .await
        .unwrap();

    let filter = doc! {"_id": &admitted.id};
    assert_eq!(
        store
            .agent_access_requests
            .update_one(filter.clone(), doc! {"$set": {"record.created_at": second}})
            .await
            .unwrap()
            .matched_count,
        1
    );
    let saved = store
        .read_access_request(&admitted.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.created_at, before.appended_at);
    assert_eq!(saved.created_at, after.appended_at);
    assert!(before.seq < after.seq);

    let replay = access
        .request(requester.clone(), proposal.clone())
        .await
        .unwrap();
    assert_eq!(replay, saved.view());
    let denied = store
        .deny_agent_access(&requester.owner, agent, &admitted.id, "skip-inventory")
        .await
        .unwrap();
    assert_eq!(denied.phase, AgentAccessPhase::Denied);
    for request in [admitted, saved.view(), replay, denied.view()] {
        assert_eq!(
            serde_json::to_value(request).unwrap()["conversation_sequence"],
            before.seq,
            "the request belongs after the inventory and before the later message"
        );
    }

    store
        .agent_access_requests
        .update_one(
            filter.clone(),
            doc! {"$unset": {"record.conversation_sequence": ""}},
        )
        .await
        .unwrap();
    let legacy = access.request(requester, proposal).await.unwrap();
    assert!(serde_json::to_value(legacy)
        .unwrap()
        .get("conversation_sequence")
        .is_none());
    let raw = store
        .agent_access_requests
        .find_one(filter)
        .await
        .unwrap()
        .unwrap();
    assert!(!raw
        .get_document("record")
        .unwrap()
        .contains_key("conversation_sequence"));
    client.database(&database).drop().await.unwrap();
}

struct CatalogSource {
    owner: SubjectId,
    catalog: RequestableCatalog,
    online: AtomicBool,
    reads: AtomicUsize,
}

#[async_trait::async_trait]
impl RequestableCatalogSource for CatalogSource {
    async fn requestable_catalog(
        &self,
        owner: &SubjectId,
        credential: Option<&AuthoringCredential>,
    ) -> Result<RequestableCatalog, AgentAccessError> {
        assert_eq!(owner, &self.owner);
        assert!(credential.is_none());
        self.reads.fetch_add(1, Ordering::Relaxed);
        if self.online.load(Ordering::Relaxed) {
            Ok(self.catalog.clone())
        } else {
            Err(AgentAccessError::Unavailable)
        }
    }
}

fn catalog_access(
    store: Arc<MongoSandboxStore>,
    requester: &AgentAccessRequester,
    enabled: bool,
) -> (Arc<AgentAccessService>, Arc<CatalogSource>) {
    let source = Arc::new(CatalogSource {
        owner: requester.owner.clone(),
        catalog: RequestableCatalog::new(vec![RequestableService {
            catalog_id: "catalog-formalization".into(),
            slug: "formalization".into(),
            name: "Formalization".into(),
            approval_fingerprint: "a".repeat(64),
        }])
        .unwrap(),
        online: AtomicBool::new(true),
        reads: AtomicUsize::new(0),
    });
    let auth = crate::auth::AuthState::in_memory(
        crate::auth::http_projection::PROJECTION,
        crate::auth::AuthMode::Trusted {
            subject: requester.owner.to_string(),
        },
        None,
    );
    let access = AgentAccessService::new(store, auth, Arc::new(SandboxPolicy::default()))
        .with_requestable_catalog(source.clone(), enabled);
    (access, source)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn requestable_catalog_replays_skip_and_approval_without_a_fresh_read() {
    let (client, database, store, state) =
        crate::store::agent_access_tools::tests::persisted().await;
    let creation = state.creation.unwrap();
    crate::store::agent_access_tools::tests::publish(&store, &creation.agent_id).await;
    let snapshot = store
        .agent_provenance_snapshot(&creation.agent_id)
        .await
        .unwrap();
    let sandbox = snapshot.resource.lineage.sandbox;
    let requester = AgentAccessRequester {
        agent_id: creation.agent_id.clone(),
        owner: sandbox.owner.clone(),
        sandbox_id: sandbox.id.clone(),
        conversation: "original-native".into(),
        runtime: sandbox.runtime.clone().unwrap(),
        creation,
    };
    let service = ServiceId::new("formalization");
    let (access, source) = catalog_access(store.clone(), &requester, true);
    let mut proposal = AgentAccessProposal {
        request_key: "formalization-absent".into(),
        retry_of: None,
        services: vec!["absent".into()],
        reason: "Submit the reviewed inventory".into(),
    };
    for input in [
        json!({"query":"Formalization"}),
        json!({"catalog_id":"catalog-formalization"}),
        json!({"slug":"formalization"}),
    ] {
        let lookup = serde_json::from_value::<CatalogLookup>(input).unwrap();
        let reply = access
            .search_catalog(requester.clone(), lookup)
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(reply).unwrap(),
            json!({"status":"found","items":[{
                "slug":"formalization","catalog_id":"catalog-formalization","name":"Formalization",
                "requestable":true,"granted":false
            }],"more":false})
        );
    }
    let lookup = serde_json::from_value::<CatalogLookup>(json!({"slug":"absent"})).unwrap();
    let reply = access
        .search_catalog(requester.clone(), lookup)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(reply).unwrap(),
        json!({"status":"unlisted"})
    );
    assert_eq!(
        access.request(requester.clone(), proposal.clone()).await,
        Err(AgentAccessError::CatalogUnlisted)
    );
    source.online.store(false, Ordering::Relaxed);
    assert_eq!(
        access.request(requester.clone(), proposal.clone()).await,
        Err(AgentAccessError::CatalogUnavailable)
    );
    assert!(store
        .list_agent_access_requests(&requester.owner, &requester.agent_id)
        .await
        .unwrap()
        .is_empty());

    source.online.store(true, Ordering::Relaxed);
    proposal.services = vec![service.to_string()];
    proposal.request_key = "formalization-skip".into();
    let pending = access
        .request(requester.clone(), proposal.clone())
        .await
        .unwrap();
    assert_eq!(pending.status, AgentAccessStatus::Pending);
    source.online.store(false, Ordering::Relaxed);
    let reads_before_replay = source.reads.load(Ordering::Relaxed);
    assert_eq!(
        access.request(requester.clone(), proposal.clone()).await,
        Ok(pending.clone())
    );
    let denied = store
        .deny_agent_access(
            &requester.owner,
            &requester.agent_id,
            &pending.id,
            "skip-formalization",
        )
        .await
        .unwrap();
    assert_eq!(denied.phase, AgentAccessPhase::Denied);
    let replay = access
        .request(requester.clone(), proposal.clone())
        .await
        .unwrap();
    assert_eq!(
        (replay.id, replay.status),
        (pending.id, AgentAccessStatus::Denied)
    );
    assert_eq!(source.reads.load(Ordering::Relaxed), reads_before_replay);
    assert_eq!(
        store
            .get_sandbox(&sandbox.id)
            .await
            .unwrap()
            .unwrap()
            .credential,
        sandbox.credential
    );

    source.online.store(true, Ordering::Relaxed);
    proposal.request_key = "formalization-approve".into();
    let pending = access
        .request(requester.clone(), proposal.clone())
        .await
        .unwrap();
    assert_eq!(pending.status, AgentAccessStatus::Pending);
    let effective = sandbox.credential.effective_reaches();
    let mut scope = effective.clone();
    scope.push(service);
    scope.sort();
    let selection = ApprovalSelection {
        approver: Approver::Owner,
        owner: &requester.owner,
        agent: &requester.agent_id,
        request: &pending.id,
        scope: &scope,
        connection: None,
        binding: None,
        key: "approve-formalization",
    };
    let authorization = AgentAuthorizationRevision {
        replay_principal: None,
        authority_id: "personal:fixture".into(),
        policy_revision: 1,
        grant_revision: None,
    };
    assert_eq!(
        store
            .approve_agent_access_with_catalog(&selection, &[], authorization.clone(), None, None)
            .await,
        Err(AgentAccessError::CatalogUnavailable)
    );
    let ApprovalCatalog::Pending(Some(proof), requested) = store
        .agent_access_approval_catalog(&selection)
        .await
        .unwrap()
    else {
        panic!("expected pending catalog-bound decision");
    };
    assert_eq!(requested, proposal.services);
    source.catalog.verify_bindings(&proof.bindings).unwrap();
    let approved = store
        .approve_agent_access_with_catalog(
            &selection,
            &[],
            authorization.clone(),
            Some(proof),
            None,
        )
        .await
        .unwrap();
    assert_eq!(approved.phase, AgentAccessPhase::Connecting);
    assert_eq!(
        approved.conversation_sequence,
        pending.conversation_sequence
    );
    source.online.store(false, Ordering::Relaxed);
    let ApprovalCatalog::Replay(replayed) = store
        .agent_access_approval_catalog(&selection)
        .await
        .unwrap()
    else {
        panic!("expected saved approval during the catalog outage");
    };
    assert_eq!(*replayed, approved);
    assert_eq!(
        store
            .approve_agent_access_with_catalog(&selection, &[], authorization, None, None)
            .await,
        Ok(approved)
    );
    assert_eq!(
        store
            .get_sandbox(&sandbox.id)
            .await
            .unwrap()
            .unwrap()
            .credential,
        sandbox.credential
    );
    assert_eq!(
        store
            .list_agent_access_requests(&requester.owner, &requester.agent_id)
            .await
            .unwrap()
            .len(),
        2
    );
    client.database(&database).drop().await.unwrap();
}

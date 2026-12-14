use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

use layer2_core::profiles::authoring::AuthoringCredential;
use layer2_core::sandbox::agent_access::AgentAccessStatus;
use layer2_core::sandbox::agent_access_catalog::{
    CatalogLookup, RequestableCatalog, RequestableCatalogSource, RequestableService,
};
use layer2_core::sandbox::agent_access_tool::AgentAccessToolAdmission;
use layer2_core::sandbox::store::{AgentProvenanceStore, SandboxStore};
use layer2_core::sandbox::SandboxPolicy;
use serde_json::json;

use super::*;
use crate::agent_access::AgentAccessService;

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
    let source = Arc::new(CatalogSource {
        owner: requester.owner.clone(),
        catalog: RequestableCatalog::new(vec![RequestableService {
            catalog_id: "catalog-formalization".into(),
            slug: service.to_string(),
            name: "Formalization".into(),
            approval_fingerprint: "a".repeat(64),
        }])
        .unwrap(),
        online: AtomicBool::new(true),
        reads: AtomicUsize::new(0),
    });
    let auth = crate::auth::AuthState::in_memory(
        crate::auth::AuthMode::Trusted {
            subject: requester.owner.to_string(),
        },
        None,
    );
    let access = AgentAccessService::new(store.clone(), auth, Arc::new(SandboxPolicy::default()))
        .with_requestable_catalog(source.clone(), true);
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
            .approve_agent_access_with_catalog(&selection, &[], authorization.clone(), None)
            .await,
        Err(AgentAccessError::CatalogUnavailable)
    );
    let ApprovalCatalog::Bound(proof) = store
        .agent_access_approval_catalog(&selection)
        .await
        .unwrap()
    else {
        panic!("expected pending catalog-bound decision");
    };
    source.catalog.verify_bindings(&proof.bindings).unwrap();
    let approved = store
        .approve_agent_access_with_catalog(&selection, &[], authorization.clone(), Some(proof))
        .await
        .unwrap();
    assert_eq!(approved.phase, AgentAccessPhase::Connecting);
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
            .approve_agent_access_with_catalog(&selection, &[], authorization, None)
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

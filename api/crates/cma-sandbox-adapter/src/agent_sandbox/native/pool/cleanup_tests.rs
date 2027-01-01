use super::{
    fixture::Fixture,
    home_tests::{adopted, assigned, MEMBER, VOLUME},
    *,
};
use serde_json::{json, Value};

const PODS: &str = "/api/v1/namespaces/cma-test/pods";
const POD: &str = "/api/v1/namespaces/cma-test/pods/warm-member";

fn claim_named_member(fixture: &Fixture, claim: &NativePoolClaim, mut row: Value) -> String {
    let (collection, _) = MEMBER.rsplit_once('/').unwrap();
    let path = format!("{collection}/{}", claim.name);
    let metadata = row["metadata"].as_object_mut().unwrap();
    metadata.insert("name".into(), json!(claim.name));
    metadata.insert("uid".into(), json!("claim-named-member"));
    metadata.insert("resourceVersion".into(), json!("52"));
    assert!(metadata.remove("ownerReferences").is_some());
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .rows
        .insert(path.clone(), row)
        .is_none());
    path
}

fn plan(claim: &NativePoolClaim) -> NativePoolCleanup {
    NativePoolCleanup {
        request: claim.request.clone(),
        claim: Some(claim.clone()),
        members: Vec::new(),
    }
}

fn pod(fixture: &Fixture, member: &str, uid: &str) {
    fixture.state.lock().unwrap().rows.insert(format!("{PODS}/{member}"), json!({"apiVersion":"v1","kind":"Pod",
        "metadata":{"name":member,"namespace":"cma-test","uid":"pod-uid","resourceVersion":"52",
            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":member,"uid":uid,"controller":true}]}}));
}

#[tokio::test]
async fn unadmitted_cleanup_records_member_before_delete_and_waits_for_orphan_pods_before_pvc() {
    let fixture = Fixture::new().await;
    let claim = assigned(&fixture).await;
    pod(&fixture, "warm-member", "member-uid");
    let initial = plan(&claim);
    assert!(fixture.client.cleanup(&initial).await.is_err());
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .all(|(call, _)| !call.starts_with("DELETE ")));
    let planned = fixture.client.plan_cleanup(&initial).await.unwrap();
    assert_eq!(
        planned.members,
        [NativePoolMember {
            pvc_uid: Some("pvc-uid".into()),
            name: "warm-member".into(),
            uid: "member-uid".into()
        }]
    );
    let restored: NativePoolCleanup =
        serde_json::from_slice(&serde_json::to_vec(&planned).unwrap()).unwrap();
    assert!(fixture.client.cleanup(&restored).await.is_err());
    {
        let state = fixture.state.lock().unwrap();
        let deletes: Vec<_> = state
            .calls
            .iter()
            .filter(|(call, _)| call.starts_with("DELETE "))
            .collect();
        assert!(deletes[0].0.ends_with(&claim.name));
        assert_eq!(deletes[1].0, format!("DELETE {MEMBER}"));
        assert!(state.rows.contains_key(VOLUME));
    }
    fixture.state.lock().unwrap().rows.remove(POD);
    fixture.client.cleanup(&restored).await.unwrap();
    assert!(!fixture.state.lock().unwrap().rows.contains_key(VOLUME));
    fixture.client.cleanup(&restored).await.unwrap();
}

#[tokio::test]
async fn cleanup_refuses_claim_named_member_without_an_owner_reference() {
    let fixture = Fixture::new().await;
    let mut claim = assigned(&fixture).await;
    fixture.edit("sandboxclaims", &claim.name, |row| {
        row["status"] = json!({});
    });
    claim.sandbox_name = None;
    let member = fixture.state.lock().unwrap().rows[MEMBER].clone();
    assert!(fixture.state.lock().unwrap().rows.remove(MEMBER).is_some());
    let member_path = claim_named_member(&fixture, &claim, member);
    let before = fixture.state.lock().unwrap().calls.len();
    let initial = plan(&claim);
    assert!(matches!(
        fixture.client.cleanup(&initial).await,
        Err(crate::AdapterError::Rejected(message)) if message == "native cleanup member has another owner"
    ));
    {
        let mut state = fixture.state.lock().unwrap();
        assert!(state.calls[before..]
            .iter()
            .all(|(call, _)| call.starts_with("GET ")));
        assert!(state.rows.remove(&member_path).is_some());
    }
    fixture.client.cleanup(&initial).await.unwrap();
}

#[tokio::test]
async fn lost_claim_receipt_is_recovered_without_creation_and_retained_disk_goes_to_home_store() {
    let fixture = Fixture::new().await;
    let claim = assigned(&fixture).await;
    let home = adopted(&fixture, &claim).await;
    let initial = NativePoolCleanup {
        request: claim.request.clone(),
        claim: None,
        members: Vec::new(),
    };
    let before = fixture.state.lock().unwrap().calls.len();
    let planned = fixture.client.plan_cleanup(&initial).await.unwrap();
    assert_eq!(planned.claim.as_ref().unwrap().uid, claim.uid);
    fixture.lost("DELETE", "sandboxclaims");
    assert!(fixture.client.cleanup(&planned).await.is_err());
    fixture.client.cleanup(&planned).await.unwrap();
    assert!(fixture.state.lock().unwrap().rows.contains_key(VOLUME));
    assert!(fixture.state.lock().unwrap().calls[before..]
        .iter()
        .all(|(call, _)| !call.starts_with("POST ")));
    use crate::HomeVolumeStore;
    home_tests::homes(&fixture)
        .remove(&home.request, None)
        .await
        .unwrap();
    assert!(!fixture.state.lock().unwrap().rows.contains_key(VOLUME));
}

#[tokio::test]
async fn missing_claim_does_not_hide_unreported_member_or_replaced_claim_member_and_pvc() {
    for change in ["unreported", "claim", "member", "volume", "orphan"] {
        let fixture = Fixture::new().await;
        let mut claim = assigned(&fixture).await;
        if change == "unreported" {
            fixture.edit("sandboxclaims", &claim.name, |row| {
                row["status"] = json!({});
            });
            claim.sandbox_name = None;
        }
        let planned = fixture.client.plan_cleanup(&plan(&claim)).await.unwrap();
        match change {
            "claim" => fixture.edit("sandboxclaims", &claim.name, |row| {
                row["metadata"]["uid"] = json!("replacement")
            }),
            "member" => {
                fixture.state.lock().unwrap().rows.get_mut(MEMBER).unwrap()["metadata"]["uid"] =
                    json!("replacement")
            }
            "volume" => {
                fixture.state.lock().unwrap().rows.get_mut(VOLUME).unwrap()["metadata"]
                    ["ownerReferences"][0]["uid"] = json!("replacement")
            }
            "orphan" => pod(&fixture, "warm-member", "unknown-uid"),
            _ => (),
        }
        let result = fixture.client.cleanup(&planned).await;
        if change == "unreported" {
            result.unwrap();
        } else {
            assert!(result.is_err(), "{change}");
            assert!(fixture.state.lock().unwrap().rows.contains_key(VOLUME));
        }
    }
}

#[tokio::test]
async fn unknown_claim_cannot_finish_or_touch_another_live_member() {
    let fixture = Fixture::new().await;
    let claim = assigned(&fixture).await;
    pod(&fixture, "warm-member", "member-uid");
    let mut other = claim.request.clone();
    other.home.sandbox_id = "other-sandbox".into();
    let empty = NativePoolCleanup {
        request: other,
        claim: None,
        members: Vec::new(),
    };
    let before = fixture.state.lock().unwrap().calls.len();
    assert_eq!(fixture.client.plan_cleanup(&empty).await.unwrap(), empty);
    assert!(matches!(
        fixture.client.cleanup(&empty).await,
        Err(crate::AdapterError::Unavailable(message))
            if message == "native Claim creation outcome is unknown"
    ));
    assert!(fixture.state.lock().unwrap().calls[before..]
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));
}

#[tokio::test]
async fn late_orphan_claim_persists_cleanup_authority_and_retained_pvc_still_waits_for_pods() {
    let fixture = Fixture::new().await;
    let claim = assigned(&fixture).await;
    let home = adopted(&fixture, &claim).await;
    pod(&fixture, "warm-member", "member-uid");
    let inventory = fixture.client.inventory_claims().await.unwrap();
    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].uid, claim.uid);
    let before = fixture.state.lock().unwrap().calls.len();
    assert!(fixture.client.reclaim_claim(&inventory[0]).await.is_err());
    {
        let state = fixture.state.lock().unwrap();
        let calls = &state.calls[before..];
        let recorded = calls
            .iter()
            .position(|(call, body)| {
                call.starts_with("PATCH ")
                    && body["metadata"]["annotations"]["cma/native-cleanup"].is_string()
            })
            .unwrap();
        let deleted = calls
            .iter()
            .position(|(call, _)| call.starts_with("DELETE "))
            .unwrap();
        assert!(recorded < deleted);
    }
    assert!(fixture.client.inventory_claims().await.unwrap().is_empty());
    assert!(fixture.client.cleanup_retained_home(&home).await.is_err());
    fixture.state.lock().unwrap().rows.remove(POD);
    fixture.client.cleanup_retained_home(&home).await.unwrap();
    use crate::HomeVolumeStore;
    home_tests::homes(&fixture)
        .remove(&home.request, Some(&home.receipt))
        .await
        .unwrap();
}

#[tokio::test]
async fn refused_claim_rollback_rejects_a_recorded_identity_without_provider_reads() {
    use std::sync::atomic::Ordering::SeqCst;

    use crate::agent_sandbox::native::{
        allocation_dispatch, allocation_rollback::tests::Journal, AgentSandboxClient,
    };
    use crate::create_allocation::{
        AllocationDispatchJournal, AllocationPost, AllocationResource, AllocationRollbackJournal,
        CreateAllocation, CreateAllocationClaim, CreateAllocationRollback,
    };
    let fixture = Fixture::new().await;
    let mut spec = super::tests::spec();
    spec.home.mode = crate::HomeVolumeMode::NativeVctEmptyV1;
    spec.home.template_name.clear();
    spec.home.template_generation.clear();
    let claim = super::home_tests::assigned_spec(&fixture, &spec).await;
    let config = super::super::tests::config();
    let provider = AgentSandboxClient::new(fixture.kubernetes.clone(), config.clone(), "fixture").unwrap();
    let desired = model::claim_for_receipt(&config, &claim).unwrap();
    let scope = crate::HomeVolumeScope::from_authority(
        "agent-sandbox-v1beta1",
        &["fixture", &config.namespace, &config.deployment],
    ).unwrap();
    let allocation = CreateAllocation {
        sandbox_id: claim.request.home.sandbox_id.clone(),
        allocation_id: format!("sbx-{}", claim.request.home.sandbox_id),
        operation_id: "refused-claim-fixture".into(),
        originating_fence: 1,
        runtime_generation: claim.request.runtime_generation,
    };
    let post = AllocationPost {
        allocation: allocation.clone(),
        scope: scope.clone(),
        namespace: config.namespace.clone(),
        resource: AllocationResource::Claim,
        name: claim.name.clone(),
        request_digest: allocation_dispatch::request_digest(&desired).unwrap(),
    };
    let target = CreateAllocationClaim {
        request: claim.request.clone(),
        recorded: Some(claim),
    };
    let home_scope = target.request.home.scope.as_ref().unwrap();
    let rollback = CreateAllocationRollback {
        allocation,
        owner_member: "successor".into(),
        owner_epoch: 2,
        write_fence: 2,
        action_key: "fixture-fence".into(),
        original_runtime: None,
        native_claim: Some(Box::new(target.clone())),
    };
    let journal = Journal::default();
    journal.begin_post(&post).await.unwrap();
    journal.refuse_post(&post).await.unwrap();
    journal.closed.store(true, SeqCst);
    let record = journal.fenced_post(&rollback, AllocationResource::Claim).await.unwrap().unwrap();
    fixture.state.lock().unwrap().calls.clear();
    assert!(matches!(
        provider.warm_pools().finalize_create_claim(
            &rollback, &target, &journal, home_scope, record, None,
        ).await,
        Err(crate::AdapterError::Rejected(detail)) if detail == "refused Create has a native Claim identity"
    ));
    assert!(fixture.state.lock().unwrap().calls.is_empty());
}

#[tokio::test]
async fn prepared_rollback_checkpoints_the_exact_member_before_provider_delete() {
    use crate::create_allocation::{
        CreateAllocation, CreateAllocationClaim, CreateAllocationRollback, PreparedClaimRollbackJournal,
    };
    use std::sync::Mutex;

    #[derive(Default)]
    struct Checkpoint(Mutex<Option<NativePoolCleanup>>);

    #[async_trait::async_trait]
    impl PreparedClaimRollbackJournal for Checkpoint {
        async fn prepared_cleanup(&self, _: &CreateAllocationRollback) -> Result<Option<NativePoolCleanup>> {
            Ok(self.0.lock().unwrap().clone())
        }

        async fn checkpoint_prepared_cleanup(
            &self,
            _: &CreateAllocationRollback,
            prior: Option<&NativePoolCleanup>,
            next: &NativePoolCleanup,
        ) -> Result<()> {
            let mut saved = self.0.lock().unwrap();
            assert_eq!(saved.as_ref(), prior);
            *saved = Some(next.clone());
            Ok(())
        }
    }

    let fixture = Fixture::new().await;
    let claim = assigned(&fixture).await;
    let member = NativePoolMember::new("warm-member".into(), "member-uid".into(), None);
    let rollback = CreateAllocationRollback {
        allocation: CreateAllocation {
            sandbox_id: claim.request.home.sandbox_id.clone(),
            allocation_id: format!("sbx-{}", claim.request.home.sandbox_id),
            operation_id: "prepared-create".into(),
            originating_fence: 1,
            runtime_generation: claim.request.runtime_generation,
        },
        owner_member: "worker".into(),
        owner_epoch: 2,
        write_fence: 2,
        action_key: "prepared-action".into(),
        original_runtime: Some(crate::RuntimeHandle("agent-sandbox:warm-member:member-uid".into())),
        native_claim: Some(Box::new(CreateAllocationClaim {
            request: claim.request.clone(),
            recorded: Some(claim),
        })),
    };
    fixture.state.lock().unwrap().calls.clear();
    let journal = Checkpoint::default();
    let replaced = NativePoolMember::new("warm-member".into(), "replaced-uid".into(), None);
    assert!(matches!(
        fixture.client.finalize_prepared_claim(&rollback, &replaced, &journal).await,
        Err(crate::AdapterError::Rejected(detail))
            if detail == "prepared Create rollback belongs to another Claim"
    ));
    assert!(fixture.state.lock().unwrap().calls.is_empty());
    assert!(matches!(
        fixture.client.finalize_prepared_claim(&rollback, &member, &journal).await,
        Ok(None)
    ));
    let saved = journal.0.lock().unwrap();
    let saved = saved.as_ref().unwrap();
    assert_eq!(saved.members.len(), 1);
    assert_eq!(saved.members[0].name, "warm-member");
    assert_eq!(saved.members[0].uid, "member-uid");
    assert!(fixture.state.lock().unwrap().calls.iter().all(|(line, _)| line.starts_with("GET ")));
}

#[tokio::test]
async fn journaled_claim_replays_lost_delete_and_waits_for_original_member_pods() {
    use std::sync::atomic::Ordering::SeqCst;

    use crate::agent_sandbox::native::{
        allocation_dispatch, allocation_rollback::tests::Journal, AgentSandboxClient,
    };
    use crate::create_allocation::{
        AllocationDispatchJournal, AllocationPost, AllocationResource, AllocationSend,
        CreateAllocation, CreateAllocationClaim, CreateAllocationRollback,
    };

    let fixture = Fixture::new().await;
    let mut spec = super::tests::spec();
    spec.home.mode = crate::HomeVolumeMode::NativeVctEmptyV1;
    spec.home.template_name.clear();
    spec.home.template_generation.clear();
    let claim = super::home_tests::assigned_spec(&fixture, &spec).await;
    let member = fixture.state.lock().unwrap().rows[MEMBER].clone();
    pod(&fixture, "warm-member", "member-uid");
    let config = super::super::tests::config();
    let provider =
        AgentSandboxClient::new(fixture.kubernetes.clone(), config.clone(), "fixture").unwrap();
    let desired = model::claim(&config, &claim.request).unwrap();
    let scope = crate::HomeVolumeScope::from_authority(
        "agent-sandbox-v1beta1",
        &["fixture", &config.namespace, &config.deployment],
    )
    .unwrap();
    let allocation = CreateAllocation {
        sandbox_id: claim.request.home.sandbox_id.clone(),
        allocation_id: format!("sbx-{}", claim.request.home.sandbox_id),
        operation_id: "fixture-create".into(),
        originating_fence: 1,
        runtime_generation: claim.request.runtime_generation,
    };
    let post = AllocationPost {
        allocation: allocation.clone(),
        scope,
        namespace: config.namespace,
        resource: AllocationResource::Claim,
        name: claim.name.clone(),
        request_digest: allocation_dispatch::request_digest(&desired).unwrap(),
    };
    // The fixture's original Claim POST has applied, and its reply was lost.
    fixture.edit("sandboxclaims", &claim.name, |row| {
        row["metadata"]["annotations"][allocation_dispatch::DISPATCH_ANNOTATION] =
            json!(crate::provider_request_digest(&post).unwrap());
    });
    let journal = Journal::default();
    assert_eq!(
        journal.begin_post(&post).await.unwrap(),
        AllocationSend::Send
    );
    journal.closed.store(true, SeqCst);
    assert_eq!(
        journal.begin_post(&post).await.unwrap(),
        AllocationSend::Closed
    );
    let rollback = CreateAllocationRollback {
        allocation,
        owner_member: "successor".into(),
        owner_epoch: 2,
        write_fence: 2,
        action_key: "fixture-fence".into(),
        original_runtime: Some(cma_runtime_wire::runtime::RuntimeHandle(
            "agent-sandbox:warm-member:member-uid".into(),
        )),
        native_claim: Some(Box::new(CreateAllocationClaim {
            request: claim.request.clone(),
            recorded: Some(claim.clone()),
        })),
    };
    let before = fixture.state.lock().unwrap().calls.len();
    let claim_path = format!("{}/sandboxclaims/{}", super::fixture::prefix(), claim.name);
    let claim_read = fixture.gate(format!("GET {claim_path}"), None);
    let lose_custody = async {
        claim_read.entered.notified().await;
        journal.closed.store(false, SeqCst);
        claim_read.release.notify_one();
    };
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        tokio::join!(
            provider.finalize_create_allocation(&rollback, &journal),
            lose_custody
        )
    })
    .await
    .unwrap();
    assert!(matches!(
        result,
        Err(crate::AdapterError::Unavailable(message))
            if message == "Create rollback Claim custody changed"
    ));
    journal.closed.store(true, SeqCst);

    journal.refuse_claim_checkpoint.store(true, SeqCst);
    assert!(matches!(
        provider.finalize_create_allocation(&rollback, &journal).await,
        Err(crate::AdapterError::Unavailable(message))
            if message == "Create rollback Claim custody changed"
    ));
    assert!(journal
        .claim
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .claim_cleanup
        .is_none());
    journal.refuse_claim_checkpoint.store(false, SeqCst);

    assert!(provider
        .finalize_create_allocation(&rollback, &journal)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        journal
            .claim
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .claim_cleanup
            .as_ref()
            .unwrap()
            .members[0]
            .uid,
        "member-uid",
    );
    assert!(fixture.state.lock().unwrap().calls[before..]
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));
    fixture.lost("DELETE", "sandboxclaims");
    assert!(matches!(
        provider.finalize_create_allocation(&rollback, &journal).await,
        Err(crate::AdapterError::Unavailable(message))
            if message == "Kubernetes Sandbox operation failed"
    ));

    // The finalizer captured its checkpoint. Change custody while it reads
    // the original member, before the guarded DELETE.
    let member_read = fixture.gate(format!("GET {MEMBER}"), None);
    let finalizing = provider.finalize_create_allocation(&rollback, &journal);
    let replace_custody = async {
        member_read.entered.notified().await;
        journal.closed.store(false, SeqCst);
        member_read.release.notify_one();
    };
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        tokio::join!(finalizing, replace_custody)
    })
    .await
    .unwrap();
    assert!(matches!(
        result,
        Err(crate::AdapterError::Unavailable(message))
            if message == "Create rollback Claim custody changed"
    ));
    assert!(fixture.state.lock().unwrap().rows.contains_key(MEMBER));
    journal.closed.store(true, SeqCst);

    let pods = POD.rsplit_once('/').unwrap().0;
    fixture.state.lock().unwrap().read_replies.push_back((
        pods.into(),
        500,
        json!({"apiVersion": "v1", "kind": "Status", "status": "Failure", "code": 500,
            "reason": "InternalError", "message": "synthetic Pod inventory failure"}),
    ));
    assert!(matches!(
        provider.finalize_create_allocation(&rollback, &journal).await,
        Err(crate::AdapterError::Unavailable(message))
            if message == "Kubernetes Sandbox operation failed"
    ));
    assert!(fixture.state.lock().unwrap().read_replies.is_empty());
    // Once the Pod read succeeds, the observed orphan is ordinary pending.
    assert!(provider
        .finalize_create_allocation(&rollback, &journal)
        .await
        .unwrap()
        .is_none());
    {
        let mut state = fixture.state.lock().unwrap();
        assert!(!state.rows.contains_key(MEMBER));
        assert!(state.rows.contains_key(VOLUME));
        assert!(state.rows.remove(POD).is_some());
    }
    // The first empty Pod snapshot is ready. Add an unowned same-name member
    // before the final controller read, after cleanup has checked its plan.
    let pod_list = fixture.gate(format!("WATCH {pods}"), None);
    let appear = async {
        pod_list.entered.notified().await;
        let path = claim_named_member(&fixture, &claim, member);
        pod_list.release.notify_one();
        path
    };
    let (result, member_path) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        tokio::join!(
            provider.finalize_create_allocation(&rollback, &journal),
            appear
        )
    })
    .await
    .unwrap();
    assert!(result.unwrap().is_none());
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .rows
        .remove(&member_path)
        .is_some());

    let proof = provider
        .finalize_create_allocation(&rollback, &journal)
        .await
        .unwrap()
        .unwrap();
    assert!(proof.matches(&rollback));
    assert_eq!(proof.claim().unwrap().uid, claim.uid);
    assert_eq!(proof.claim_cleanup().unwrap().members[0].uid, "member-uid");
    let state = fixture.state.lock().unwrap();
    assert!(state.calls[before..]
        .iter()
        .all(|(call, _)| !call.starts_with("POST ")));
    let deletes: Vec<_> = state.calls[before..]
        .iter()
        .filter(|(call, _)| call.starts_with("DELETE "))
        .collect();
    assert_eq!(deletes.len(), 2);
    assert!(deletes[0].0.ends_with(&claim.name));
    assert_eq!(deletes[0].1["preconditions"]["uid"], claim.uid);
    assert_eq!(deletes[1].0, format!("DELETE {MEMBER}"));
    assert_eq!(deletes[1].1["preconditions"]["uid"], "member-uid");
}

#[tokio::test]
async fn historical_pvc_replacement_survives_before_the_read_and_before_the_delete() {
    for replace_before_read in [true, false] {
        let fixture = Fixture::new().await;
        let claim = assigned(&fixture).await;
        let durable = fixture.client.plan_cleanup(&plan(&claim)).await.unwrap();
        assert_eq!(durable.members[0].pvc_uid.as_deref(), Some("pvc-uid"));
        let replace = || {
            let mut state = fixture.state.lock().unwrap();
            let meta = &mut state.rows.get_mut(VOLUME).unwrap()["metadata"];
            meta["uid"] = json!("replacement-pvc-uid");
            meta["resourceVersion"] = json!("730");
        };
        let before = fixture.state.lock().unwrap().calls.len();
        if replace_before_read {
            replace();
            assert!(fixture.client.cleanup(&durable).await.is_err());
        } else {
            // Hold the final PVC GET reply after it captured the original. The fixture
            // API enforces the real UID/RV preconditions on the ensuing DELETE.
            let gate = fixture.gate(format!("GET {VOLUME}"), Some(format!("WATCH {PODS}")));
            let release = async {
                tokio::time::timeout(std::time::Duration::from_secs(15), gate.entered.notified())
                    .await
                    .expect("cleanup must inspect the PVC after observing Pod absence");
                replace();
                gate.release.notify_one();
            };
            let (result, ()) = tokio::join!(fixture.client.cleanup(&durable), release);
            assert!(result.is_err());
        }
        let state = fixture.state.lock().unwrap();
        assert_eq!(state.rows[VOLUME]["metadata"]["uid"], "replacement-pvc-uid");
        let sent: Vec<_> = state.calls[before..]
            .iter()
            .filter(|(call, _)| *call == format!("DELETE {VOLUME}"))
            .collect();
        if replace_before_read {
            assert!(sent.is_empty());
        } else {
            assert_eq!(sent.len(), 1);
            let preconditions = &sent[0].1["preconditions"];
            assert_eq!(preconditions["uid"], "pvc-uid");
            assert_ne!(preconditions["resourceVersion"], "730");
        }
    }
}

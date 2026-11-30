use super::super::admission::tests::Admission;
use super::super::{
    fixture::{prefix, Fixture},
    tests::spec,
    ColdPoolMutation, ColdPoolResponse, NativePoolTarget,
};
use super::*;
use kube::api::{Patch, PatchParams};
use serde_json::json;
use serde_json::Value;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

const CUTOFF: i64 = 1_735_689_600;

struct MutationSwitch(AtomicBool);

#[async_trait::async_trait]
impl ColdPoolMutationGuard for MutationSwitch {
    async fn allows(&self, _: &NativePoolBinding) -> Result<bool> {
        Ok(self.0.load(Ordering::SeqCst))
    }

    async fn admit_dispatch(
        &self,
        binding: &NativePoolBinding,
        operation: ColdPoolOperation,
        namespace: &str,
        resource_version: &str,
    ) -> Result<Option<String>> {
        if !self.allows(binding).await? {
            return Ok(None);
        }
        fixture_dispatch_key(binding, operation, namespace, resource_version).map(Some)
    }
}

#[derive(Default)]
struct TemplateSettlement {
    acknowledgements: AtomicUsize,
    absences: AtomicUsize,
}

#[async_trait::async_trait]
impl ColdPoolMutationGuard for TemplateSettlement {
    async fn allows(&self, _: &NativePoolBinding) -> Result<bool> {
        Ok(true)
    }

    async fn admit_dispatch(
        &self,
        binding: &NativePoolBinding,
        operation: ColdPoolOperation,
        namespace: &str,
        resource_version: &str,
    ) -> Result<Option<String>> {
        fixture_dispatch_key(binding, operation, namespace, resource_version).map(Some)
    }

    async fn observe(
        &self,
        binding: &NativePoolBinding,
        request: &ColdPoolMutation,
        response: ColdPoolResponse,
    ) -> Result<bool> {
        let key = fixture_dispatch_key(
            binding,
            request.operation,
            &request.namespace,
            &request.resource_version,
        )?;
        assert_eq!(
            *request,
            ColdPoolMutation::from_dispatch_key(
                binding,
                request.operation,
                &request.namespace,
                &request.resource_version,
                &key,
            )?,
        );
        if request.operation == ColdPoolOperation::TemplateDelete {
            assert!(response.delete_acknowledged);
            self.acknowledgements.fetch_add(1, Ordering::SeqCst);
        }
        Ok(true)
    }

    async fn confirm_absence(
        &self,
        _: &NativePoolBinding,
        operation: ColdPoolOperation,
    ) -> Result<bool> {
        if operation == ColdPoolOperation::TemplateDelete {
            self.absences.fetch_add(1, Ordering::SeqCst);
        }
        Ok(true)
    }
}

fn fixture_dispatch_key(
    binding: &NativePoolBinding,
    operation: ColdPoolOperation,
    namespace: &str,
    resource_version: &str,
) -> Result<String> {
    crate::provider_request_digest(&(
        operation,
        namespace,
        operation.name_uid(binding),
        resource_version,
    ))
}

fn fenced(fixture: &Fixture) -> AgentSandboxPools {
    let mut client = fixture.client.clone();
    client.set_admission(Arc::new(Admission::default()));
    client
}

async fn candidate(fixture: &Fixture) -> NativePoolBinding {
    let mut spec = spec();
    spec.image.labels.insert(
        crate::RUNTIME_CONTRACT_LABEL.into(),
        crate::RUNTIME_CONTRACT_VERSION.into(),
    );
    let binding = fixture.client.configure(&spec, 0).await.unwrap().binding;
    let mut state = fixture.state.lock().unwrap();
    let row = state.rows.get_mut(&pool_path(&binding)).unwrap();
    row["metadata"]["generation"] = json!(1);
    row["metadata"]["creationTimestamp"] = json!("2024-01-01T00:00:00Z");
    row["status"] = json!({"observedGeneration":1,"replicas":0,"readyReplicas":0});
    binding
}

fn pool_path(binding: &NativePoolBinding) -> String {
    format!("{}/sandboxwarmpools/{}", prefix(), binding.name)
}

fn template_path(binding: &NativePoolBinding) -> String {
    format!("{}/sandboxtemplates/{}", prefix(), binding.template_name)
}

fn deletes(fixture: &Fixture) -> Vec<(String, Value)> {
    fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|(call, _)| call.starts_with("DELETE "))
        .cloned()
        .collect()
}

#[tokio::test]
async fn late_zero_replica_adoption_holds_both_definitions() {
    let fixture = Fixture::new().await;
    let binding = candidate(&fixture).await;
    let client = fenced(&fixture);
    let guard = MutationSwitch(AtomicBool::new(true));
    assert!(client
        .begin_cold_retirement(&binding, CUTOFF, &guard)
        .await
        .unwrap());

    let target = NativePoolTarget {
        target_id: format!("wp_{}", "a".repeat(64)),
        revision: 1,
        replicas: 0,
    };
    assert!(fixture
        .client
        .resize_fenced(&binding, &target)
        .await
        .is_err());
    assert!(fixture.client.resize(&binding, 0).await.is_err());
    assert!(fixture.client.configure(&binding.spec, 0).await.is_err());
    let path = pool_path(&binding);
    assert!(
        !fixture.state.lock().unwrap().rows[&path]["metadata"]["annotations"]
            .as_object()
            .unwrap()
            .contains_key("cma/native-target-v1")
    );

    // A predecessor past cutover can still submit a CAS against the marked version.
    let pool = fixture.client.pools.get(&binding.name).await.unwrap();
    let patch = json!({"metadata": {
        "uid":pool.uid(), "resourceVersion":pool.resource_version(),
        "annotations":{"cma/native-target-v1":serde_json::to_string(&target).unwrap()}
    }, "spec":{"replicas":0}});
    let adopted = fixture
        .client
        .pools
        .patch(&binding.name, &PatchParams::default(), &Patch::Merge(patch))
        .await
        .unwrap();
    assert_eq!(target_fence::retained(&adopted).unwrap(), Some(target));
    assert_eq!(
        fixture
            .client
            .cold_pool_hold(&binding, CUTOFF, true)
            .await
            .unwrap(),
        Some(ColdPoolHold::Target)
    );
    assert_eq!(
        client
            .retire_cold_pool_outcome(&binding, &guard)
            .await
            .unwrap(),
        NativePoolRetirement::PendingDrain
    );
    assert!(deletes(&fixture).is_empty());
}

#[tokio::test]
async fn deletion_resumes_at_the_original_template_after_a_restart() {
    let fixture = Fixture::new().await;
    let binding = candidate(&fixture).await;
    let fence = Arc::new(Admission::default());
    let mut client = fixture.client.clone();
    client.set_admission(fence.clone());
    let guard = MutationSwitch(AtomicBool::new(true));
    assert_eq!(
        fixture
            .client
            .cold_pool_hold(&binding, CUTOFF, false)
            .await
            .unwrap(),
        None
    );
    assert!(client
        .begin_cold_retirement(&binding, CUTOFF, &guard)
        .await
        .unwrap());
    {
        let mut state = fixture.state.lock().unwrap();
        state
            .conflict
            .push(format!("DELETE {}", template_path(&binding)));
    }
    assert!(client
        .retire_cold_pool_outcome(&binding, &guard)
        .await
        .is_err());
    {
        let state = fixture.state.lock().unwrap();
        assert!(!state.rows.contains_key(&pool_path(&binding)));
        assert!(state.rows.contains_key(&template_path(&binding)));
    }
    let mut resumed = AgentSandboxPools::new(
        fixture.kubernetes.clone(),
        super::super::super::tests::config(),
    );
    resumed.set_admission(fence);
    assert_eq!(
        resumed
            .retire_cold_pool_outcome(&binding, &guard)
            .await
            .unwrap(),
        NativePoolRetirement::Removed
    );
    let calls = deletes(&fixture);
    assert_eq!(calls.len(), 3);
    for (index, (call, request)) in calls.iter().enumerate() {
        let (path, uid) = if index == 0 {
            (pool_path(&binding), &binding.uid)
        } else {
            (template_path(&binding), &binding.template_uid)
        };
        assert_eq!(call, &format!("DELETE {path}"));
        assert_eq!(request["preconditions"]["uid"], *uid);
        assert!(request["preconditions"]["resourceVersion"]
            .as_str()
            .is_some_and(|s| !s.is_empty()));
    }
    assert_eq!(
        resumed
            .retire_cold_pool_outcome(&binding, &guard)
            .await
            .unwrap(),
        NativePoolRetirement::Removed
    );
    assert_eq!(deletes(&fixture), calls);
}

#[tokio::test]
async fn acknowledged_template_delete_needs_object_specific_absence() {
    let fixture = Fixture::new().await;
    let binding = candidate(&fixture).await;
    let client = fenced(&fixture);
    let guard = TemplateSettlement::default();
    assert!(client
        .begin_cold_retirement(&binding, CUTOFF, &guard)
        .await
        .unwrap());

    let template = template_path(&binding);
    let mut terminating = fixture.state.lock().unwrap().rows[&template].clone();
    terminating["metadata"]["deletionTimestamp"] = json!("2025-01-01T00:00:00Z");
    let pause = fixture.gate(format!("DELETE {template}"), None);
    let interrupt_reads = async {
        pause.entered.notified().await;
        let mut state = fixture.state.lock().unwrap();
        state.rows.insert(template.clone(), terminating);
        for _ in 0..2 {
            state.read_replies.push_back((
                template.clone(),
                404,
                json!({
                    "apiVersion":"v1","kind":"Status","status":"Failure",
                    "reason":"NotFound","message":"resource route missing","code":404,
                }),
            ));
        }
        pause.release.notify_one();
    };
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(
            client.retire_cold_pool_outcome(&binding, &guard),
            interrupt_reads
        )
    })
    .await
    .unwrap();
    assert!(result.is_err());
    assert_eq!(guard.acknowledgements.load(Ordering::SeqCst), 1);
    assert_eq!(guard.absences.load(Ordering::SeqCst), 0);
    assert!(client
        .retire_cold_pool_outcome(&binding, &guard)
        .await
        .is_err());
    assert_eq!(guard.absences.load(Ordering::SeqCst), 0);
    assert_eq!(
        client
            .retire_cold_pool_outcome(&binding, &guard)
            .await
            .unwrap(),
        NativePoolRetirement::PendingDeletion
    );
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .remove(&template)
        .unwrap();
    assert_eq!(
        client
            .retire_cold_pool_outcome(&binding, &guard)
            .await
            .unwrap(),
        NativePoolRetirement::Removed
    );
    assert_eq!(guard.absences.load(Ordering::SeqCst), 1);
    assert_eq!(deletes(&fixture).len(), 2);
}

#[tokio::test]
async fn replacement_and_retained_dependant_stop_definition_deletion() {
    let fixture = Fixture::new().await;
    let binding = candidate(&fixture).await;
    let client = fenced(&fixture);
    let guard = MutationSwitch(AtomicBool::new(true));
    assert!(client
        .begin_cold_retirement(&binding, CUTOFF, &guard)
        .await
        .unwrap());
    let home_path = "/api/v1/namespaces/cma-test/persistentvolumeclaims/home-retained";
    fixture.state.lock().unwrap().rows.insert(
        home_path.into(),
        json!({
            "apiVersion":"v1","kind":"PersistentVolumeClaim",
            "metadata":{"name":"home-retained","namespace":"cma-test","uid":"retained-uid",
            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1alpha1","kind":"SandboxWarmPool",
              "name":binding.name,"uid":binding.uid}]}
        }),
    );
    assert_eq!(
        client
            .retire_cold_pool_outcome(&binding, &guard)
            .await
            .unwrap(),
        NativePoolRetirement::PendingDrain
    );
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.remove(home_path);
        state.rows.get_mut(&pool_path(&binding)).unwrap()["metadata"]["uid"] = json!("new-uid");
    }
    assert!(client
        .retire_cold_pool_outcome(&binding, &guard)
        .await
        .is_err());
    assert!(deletes(&fixture).is_empty());
}

#[tokio::test]
async fn switch_revocation_after_pool_delete_preserves_template() {
    let fixture = Fixture::new().await;
    let binding = candidate(&fixture).await;
    let client = fenced(&fixture);
    let guard = MutationSwitch(AtomicBool::new(true));

    assert!(!fixture
        .client
        .begin_cold_retirement(&binding, CUTOFF, &guard)
        .await
        .unwrap());
    assert_eq!(
        fixture
            .client
            .retire_cold_pool_outcome(&binding, &guard)
            .await
            .unwrap(),
        NativePoolRetirement::PendingDrain
    );
    assert!(deletes(&fixture).is_empty());
    assert!(client
        .begin_cold_retirement(&binding, CUTOFF, &guard)
        .await
        .unwrap());

    let pause = fixture.gate(format!("DELETE {}", pool_path(&binding)), None);
    let retire = client.retire_cold_pool_outcome(&binding, &guard);
    let revoke = async {
        pause.entered.notified().await;
        assert!(!fixture
            .state
            .lock()
            .unwrap()
            .rows
            .contains_key(&pool_path(&binding)));
        guard.0.store(false, Ordering::SeqCst);
        pause.release.notify_one();
    };
    let (outcome, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(retire, revoke)
    })
    .await
    .unwrap();
    assert_eq!(outcome.unwrap(), NativePoolRetirement::PendingDrain);
    assert_eq!(
        fixture.state.lock().unwrap().rows[&template_path(&binding)]["metadata"]["uid"],
        binding.template_uid
    );
    let pool_deletes = deletes(&fixture);
    assert_eq!(pool_deletes.len(), 1);
    assert_eq!(pool_deletes[0].0, format!("DELETE {}", pool_path(&binding)));

    guard.0.store(true, Ordering::SeqCst);
    assert_eq!(
        client
            .retire_cold_pool_outcome(&binding, &guard)
            .await
            .unwrap(),
        NativePoolRetirement::Removed
    );
    let calls = deletes(&fixture);
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].0, format!("DELETE {}", template_path(&binding)));
    assert_eq!(calls[1].1["preconditions"]["uid"], binding.template_uid);
    assert!(calls[1].1["preconditions"]["resourceVersion"]
        .as_str()
        .is_some());
}

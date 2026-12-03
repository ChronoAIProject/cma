use std::{
    io,
    sync::{Arc, Mutex},
};

use http::{Method, Request, Response};
use kube::client::Body;
use serde_json::{json, Value};
use tokio::sync::Notify;

use super::*;
use crate::create_allocation::{
    with_allocation_dispatch, AllocationDispatchJournal, AllocationObject, AllocationPost,
    AllocationSend, CreateAllocation,
};

#[derive(Default)]
pub(in crate::agent_sandbox) struct Journal {
    pub(in crate::agent_sandbox) closed: std::sync::atomic::AtomicBool,
    record: Mutex<Option<RecordedAllocationPost>>,
    pub(in crate::agent_sandbox) claim: Mutex<Option<RecordedAllocationPost>>,
}

impl Journal {
    fn records(&self, resource: AllocationResource) -> &Mutex<Option<RecordedAllocationPost>> {
        match resource {
            AllocationResource::Sandbox => &self.record,
            AllocationResource::Claim => &self.claim,
        }
    }
}

#[async_trait::async_trait]
impl AllocationDispatchJournal for Journal {
    async fn begin_post(&self, post: &AllocationPost) -> Result<AllocationSend> {
        let mut record = self.records(post.resource).lock().unwrap();
        if self.closed.load(std::sync::atomic::Ordering::SeqCst) {
            return Ok(AllocationSend::Closed);
        }
        if let Some(existing) = &*record {
            assert_eq!(existing.post, *post);
            return Ok(if existing.refused {
                AllocationSend::Refused
            } else {
                AllocationSend::Observe(existing.object.clone())
            });
        }
        *record = Some(RecordedAllocationPost {
            post: post.clone(),
            object: None,
            claim_cleanup: None,
            refused: false,
        });
        Ok(AllocationSend::Send)
    }

    async fn observe_post(&self, post: &AllocationPost, object: &AllocationObject) -> Result<()> {
        let mut record = self.records(post.resource).lock().unwrap();
        let record = record.as_mut().unwrap();
        assert_eq!(record.post, *post);
        if let Some(existing) = &record.object {
            assert_eq!(existing.uid, object.uid);
        } else {
            record.object = Some(object.clone());
        }
        Ok(())
    }
    async fn refuse_post(&self, post: &AllocationPost) -> Result<()> {
        let mut record = self.records(post.resource).lock().unwrap();
        let record = record.as_mut().unwrap();
        assert_eq!(&record.post, post);
        assert!(record.object.is_none());
        record.refused = true;
        Ok(())
    }
}

#[async_trait::async_trait]
impl AllocationRollbackJournal for Journal {
    async fn fenced_post(
        &self,
        rollback: &CreateAllocationRollback,
        resource: AllocationResource,
    ) -> Result<Option<RecordedAllocationPost>> {
        Ok(self
            .records(resource)
            .lock()
            .unwrap()
            .clone()
            .filter(|record| {
                self.closed.load(std::sync::atomic::Ordering::SeqCst)
                    && rollback.owner_member == "successor"
                    && rollback.owner_epoch == 2
                    && rollback.write_fence == 2
                    && record.post.allocation == rollback.allocation
                    && record.post.resource == resource
            }))
    }
    async fn checkpoint_claim_cleanup(
        &self,
        rollback: &CreateAllocationRollback,
        post: &RecordedAllocationPost,
        cleanup: &crate::agent_sandbox::NativePoolCleanup,
    ) -> Result<bool> {
        assert_eq!(
            self.fenced_post(rollback, AllocationResource::Claim)
                .await?
                .as_ref(),
            Some(post)
        );
        self.claim.lock().unwrap().as_mut().unwrap().claim_cleanup = Some(cleanup.clone());
        Ok(true)
    }
}

#[derive(Default)]
struct Provider {
    allocation: Mutex<Option<Value>>,
    calls: Mutex<Vec<Method>>,
    post_entered: Notify,
    apply_post: Notify,
    post_applied: Notify,
    surviving_pod: std::sync::atomic::AtomicBool,
    refuse_post: std::sync::atomic::AtomicBool,
}

fn response(status: u16, value: Value) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&value).unwrap()))
        .unwrap()
}

async fn provider_response(
    provider: Arc<Provider>,
    request: Request<Body>,
) -> io::Result<Response<Body>> {
    use std::sync::atomic::Ordering::SeqCst;

    const SANDBOXES: &str = "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes";
    const CLAIMS: &str =
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxclaims";
    const PODS: &str = "/api/v1/namespaces/cma-test/pods";
    let (head, body) = request.into_parts();
    provider.calls.lock().unwrap().push(head.method.clone());
    let path = head.uri.path();
    match head.method {
        Method::POST => {
            assert_eq!(path, SANDBOXES);
            assert!(head
                .extensions
                .get::<allocation_dispatch::SingleCreateDispatch>()
                .is_some());
            if provider.refuse_post.load(SeqCst) {
                return Ok(response(
                    422,
                    json!({
                        "apiVersion": "v1", "kind": "Status", "status": "Failure",
                        "reason": "Invalid", "message": "invalid fixture spec", "code": 422,
                    }),
                ));
            }
            provider.post_entered.notify_one();
            provider.apply_post.notified().await;
            let mut object: Value =
                serde_json::from_slice(&body.collect_bytes().await.unwrap()).unwrap();
            assert!(
                object["metadata"]["annotations"][allocation_dispatch::DISPATCH_ANNOTATION]
                    .as_str()
                    .is_some()
            );
            object["metadata"]["uid"] = json!("original-controller");
            object["metadata"]["resourceVersion"] = json!("7");
            assert!(provider
                .allocation
                .lock()
                .unwrap()
                .replace(object)
                .is_none());
            provider.post_applied.notify_one();
            std::future::pending().await
        }
        Method::DELETE => {
            assert!(path.starts_with(SANDBOXES));
            let delete: Value =
                serde_json::from_slice(&body.collect_bytes().await.unwrap()).unwrap();
            assert_eq!(
                delete["preconditions"],
                json!({"uid":"original-controller","resourceVersion":"7"})
            );
            assert_eq!(delete["propagationPolicy"], "Foreground");
            provider.allocation.lock().unwrap().take().unwrap();
            Err(io::Error::from(io::ErrorKind::ConnectionReset))
        }
        Method::GET if path == SANDBOXES => {
            let items: Vec<_> = provider
                .allocation
                .lock()
                .unwrap()
                .iter()
                .cloned()
                .collect();
            Ok(response(
                200,
                json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"SandboxList",
                "metadata":{"resourceVersion":"11"},"items":items}),
            ))
        }
        Method::GET if path == CLAIMS => Ok(response(
            200,
            json!({"apiVersion":"extensions.agents.x-k8s.io/v1beta1",
                "kind":"SandboxClaimList","metadata":{"resourceVersion":"13"},"items":[]}),
        )),
        Method::GET if path.starts_with(CLAIMS) => Ok(response(
            404,
            json!({"apiVersion":"v1","kind":"Status","status":"Failure",
                "reason":"NotFound","code":404,"message":"absent"}),
        )),
        Method::GET if path == PODS => {
            let items = if provider.surviving_pod.load(SeqCst) {
                vec![json!({"apiVersion":"v1","kind":"Pod","metadata":{
                    "name":"label-less-pod","namespace":"cma-test","uid":"original-pod",
                    "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                        "name":"original","uid":"original-controller","controller":true}]
                }})]
            } else {
                vec![]
            };
            Ok(response(
                200,
                json!({"apiVersion":"v1","kind":"PodList",
                "metadata":{"resourceVersion":"12"},"items":items}),
            ))
        }
        Method::GET if path.starts_with(SANDBOXES) => {
            if let Some(object) = provider.allocation.lock().unwrap().as_ref() {
                return Ok(response(200, object.clone()));
            }
            Ok(response(
                404,
                json!({"apiVersion":"v1","kind":"Status","status":"Failure",
                "reason":"NotFound","code":404,"message":"absent"}),
            ))
        }
        _ => panic!("unexpected provider request {}", head.uri),
    }
}

#[tokio::test]
async fn fenced_create_waits_for_lost_post_and_owned_pods_then_replays_delete() {
    use std::sync::atomic::Ordering::SeqCst;

    let provider = Arc::new(Provider::default());
    let transport = provider.clone();
    let service = tower::service_fn(move |request| provider_response(transport.clone(), request));
    let client = AgentSandboxClient::new(
        kube::Client::new(service, "cma-test"),
        super::super::tests::config(),
        "fixture",
    )
    .unwrap();
    let provision = model::direct_native_provision_request();
    let request = crate::hosted::HostedDeployment::default()
        .render_request(&provision)
        .unwrap();
    let allocation = CreateAllocation {
        sandbox_id: request.metadata["cma/sandbox"].clone(),
        allocation_id: request.metadata
            [crate::provider::ProviderSandboxRequest::NATIVE_ALLOCATION_KEY]
            .clone(),
        originating_fence: 1,
        operation_id: "create-fixture".into(),
        runtime_generation: provision.generation,
    };
    let journal = Arc::new(Journal::default());
    let original = tokio::spawn(with_allocation_dispatch(
        allocation.clone(),
        journal.clone(),
        {
            let client = client.clone();
            let request = request.clone();
            async move { client.create(&request).await }
        },
    ));
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        provider.post_entered.notified(),
    )
    .await
    .expect("original POST did not reach the provider");
    journal.closed.store(true, SeqCst);
    let rollback = CreateAllocationRollback {
        allocation: allocation.clone(),
        owner_member: "successor".into(),
        owner_epoch: 2,
        write_fence: 2,
        action_key: "fence-fixture".into(),
        original_runtime: None,
        native_claim: None,
    };

    assert!(client
        .finalize_create_allocation(&rollback, journal.as_ref())
        .await
        .unwrap()
        .is_none());
    assert!(
        with_allocation_dispatch(allocation, journal.clone(), client.create(&request))
            .await
            .is_err()
    );
    assert_eq!(*provider.calls.lock().unwrap(), [Method::POST, Method::GET]);

    provider.surviving_pod.store(true, SeqCst);
    provider.apply_post.notify_one();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        provider.post_applied.notified(),
    )
    .await
    .expect("provider did not apply the held POST");
    original.abort();
    assert!(original.await.unwrap_err().is_cancelled());

    let mut stale = rollback.clone();
    stale.write_fence = 1;
    assert!(client
        .finalize_create_allocation(&stale, journal.as_ref())
        .await
        .unwrap()
        .is_none());
    assert!(!provider.calls.lock().unwrap().contains(&Method::DELETE));

    let lost_delete = client
        .finalize_create_allocation(&rollback, journal.as_ref())
        .await
        .unwrap_err();
    assert!(
        matches!(lost_delete, crate::AdapterError::Unavailable(_)),
        "{lost_delete:?}"
    );
    assert_eq!(
        journal
            .record
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .object
            .as_ref()
            .unwrap()
            .uid,
        "original-controller"
    );
    assert!(client
        .finalize_create_allocation(&rollback, journal.as_ref())
        .await
        .unwrap()
        .is_none());
    provider.surviving_pod.store(false, SeqCst);
    let finality = client
        .finalize_create_allocation(&rollback, journal.as_ref())
        .await
        .unwrap()
        .unwrap();
    assert!(finality.matches(&rollback));
    assert!(!finality.matches(&stale));
    assert_eq!(finality.controller().unwrap().uid, "original-controller");
    assert_eq!(finality.inventory_versions(), ("11", "12"));
    let calls = provider.calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|method| **method == Method::POST)
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|method| **method == Method::DELETE)
            .count(),
        1
    );
}

#[tokio::test]
async fn definitive_create_refusal_settles_without_deleting_an_allocation() {
    use std::sync::atomic::Ordering::SeqCst;

    let provider = Arc::new(Provider::default());
    provider.refuse_post.store(true, SeqCst);
    let transport = provider.clone();
    let service = tower::service_fn(move |request| provider_response(transport.clone(), request));
    let client = AgentSandboxClient::new(
        kube::Client::new(service, "cma-test"),
        super::super::tests::config(),
        "fixture",
    )
    .unwrap();
    let provision = model::direct_native_provision_request();
    let request = crate::hosted::HostedDeployment::default()
        .render_request(&provision)
        .unwrap();
    let allocation = CreateAllocation {
        sandbox_id: request.metadata["cma/sandbox"].clone(),
        allocation_id: request.metadata
            [crate::provider::ProviderSandboxRequest::NATIVE_ALLOCATION_KEY]
            .clone(),
        originating_fence: 1,
        operation_id: "refused-create-fixture".into(),
        runtime_generation: provision.generation,
    };
    let journal = Arc::new(Journal::default());
    for _ in 0..2 {
        assert!(matches!(
            with_allocation_dispatch(allocation.clone(), journal.clone(), client.create(&request),)
                .await,
            Err(crate::AdapterError::Rejected(_))
        ));
    }
    assert_eq!(*provider.calls.lock().unwrap(), [Method::POST]);
    assert!(journal.record.lock().unwrap().as_ref().unwrap().refused);
    journal.closed.store(true, SeqCst);
    let rollback = CreateAllocationRollback {
        allocation,
        owner_member: "successor".into(),
        owner_epoch: 2,
        write_fence: 2,
        action_key: "fence-fixture".into(),
        original_runtime: None,
        native_claim: None,
    };
    let proof = client
        .finalize_create_allocation(&rollback, journal.as_ref())
        .await
        .unwrap()
        .unwrap();
    assert!(proof.matches(&rollback));
    assert!(proof.controller().is_none());
    assert_eq!(proof.inventory_versions(), ("11", "12"));
    assert_eq!(
        *provider.calls.lock().unwrap(),
        [Method::POST, Method::GET, Method::GET, Method::GET]
    );
}

#[tokio::test]
async fn a_pending_claim_withholds_finality_after_the_controller_send_is_settled() {
    use std::sync::atomic::Ordering::SeqCst;

    use crate::agent_sandbox::{NativePoolBinding, NativePoolClaimRequest};
    use crate::create_allocation::CreateAllocationClaim;

    let provider = Arc::new(Provider::default());
    provider.refuse_post.store(true, SeqCst);
    let transport = provider.clone();
    let service = tower::service_fn(move |request| provider_response(transport.clone(), request));
    let config = super::super::tests::config();
    let client = AgentSandboxClient::new(
        kube::Client::new(service, "cma-test"),
        config.clone(),
        "fixture",
    )
    .unwrap();
    let provision = model::direct_native_provision_request();
    let request = crate::hosted::HostedDeployment::default()
        .render_request(&provision)
        .unwrap();
    let allocation = CreateAllocation {
        sandbox_id: request.metadata["cma/sandbox"].clone(),
        allocation_id: request.metadata
            [crate::provider::ProviderSandboxRequest::NATIVE_ALLOCATION_KEY]
            .clone(),
        originating_fence: 1,
        operation_id: "mixed-create-fixture".into(),
        runtime_generation: provision.generation,
    };
    let spec = super::super::pool::create_rollback_test_pool_spec();
    let plan = client.warm_pools().plan(&spec).unwrap();
    let prefix = &plan.config_sha256[..48];
    let target = NativePoolClaimRequest {
        home: crate::HomeVolumeRequest {
            scope: Some(client.legacy_home_scope.clone()),
            volume_id: "fixture-home".into(),
            sandbox_id: allocation.sandbox_id.clone(),
            policy: spec.home.clone(),
        },
        pool: NativePoolBinding {
            spec,
            pod_policy: plan.pod_policy,
            name: format!("cma-pool-{prefix}"),
            uid: "fixture-pool-uid".into(),
            template_name: format!("cma-template-{prefix}"),
            template_uid: "fixture-template-uid".into(),
            config_sha256: plan.config_sha256,
        },
        runtime_generation: provision.generation,
    };
    let desired = super::super::pool::create_rollback_test_claim(&config, &target).unwrap();
    let post = AllocationPost {
        allocation: allocation.clone(),
        scope: client.scope.clone(),
        namespace: config.namespace.clone(),
        resource: AllocationResource::Claim,
        name: desired.name_any(),
        request_digest: allocation_dispatch::request_digest(&desired).unwrap(),
    };
    let journal = Arc::new(Journal::default());
    assert!(
        with_allocation_dispatch(allocation.clone(), journal.clone(), client.create(&request))
            .await
            .is_err()
    );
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
        action_key: "fence-fixture".into(),
        original_runtime: None,
        native_claim: Some(Box::new(CreateAllocationClaim {
            request: target,
            recorded: None,
        })),
    };
    assert!(client
        .finalize_create_allocation(&rollback, journal.as_ref())
        .await
        .unwrap()
        .is_none());

    let mut changed = rollback.clone();
    let changed_claim = changed.native_claim.as_mut().unwrap();
    changed_claim.request.home.volume_id = "another-fixture-home".into();
    let changed_desired =
        super::super::pool::create_rollback_test_claim(&config, &changed_claim.request).unwrap();
    assert_eq!(changed_desired.name_any(), desired.name_any());
    assert_ne!(
        allocation_dispatch::request_digest(&changed_desired).unwrap(),
        post.request_digest
    );
    assert!(matches!(
        client
            .finalize_create_allocation(&changed, journal.as_ref())
            .await,
        Err(crate::AdapterError::Rejected(_))
    ));

    let known_uid = Journal {
        closed: true.into(),
        record: Mutex::new(journal.record.lock().unwrap().clone()),
        claim: Mutex::new(journal.claim.lock().unwrap().clone()),
    };
    known_uid
        .observe_post(
            &post,
            &AllocationObject {
                uid: "original-claim".into(),
                resource_version: "7".into(),
            },
        )
        .await
        .unwrap();
    assert!(known_uid
        .claim
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .claim_cleanup
        .is_none());
    assert!(matches!(
        client
            .finalize_create_allocation(&changed, &known_uid)
            .await,
        Err(crate::AdapterError::Rejected(_))
    ));

    journal.refuse_post(&post).await.unwrap();
    let proof = client
        .finalize_create_allocation(&rollback, journal.as_ref())
        .await
        .unwrap()
        .unwrap();
    assert!(proof.matches(&rollback));
    assert!(proof.controller().is_none());
    assert!(proof.claim().is_none());
    assert_eq!(proof.claim_list_version(), Some("13"));
    assert_eq!(proof.claim_compute_inventory(), Some(("11", "12")));
    let calls = provider.calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|method| **method == Method::POST)
            .count(),
        1
    );
    assert!(!calls.contains(&Method::DELETE));
}

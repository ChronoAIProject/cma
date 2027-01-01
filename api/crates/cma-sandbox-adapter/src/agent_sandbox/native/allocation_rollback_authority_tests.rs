use super::*;

#[tokio::test]
async fn controller_rollback_refuses_each_foreign_allocation_field_before_provider_read() {
    let config = crate::agent_sandbox::native::tests::config();
    let service = tower::service_fn(
        |_: Request<Body>| -> std::future::Ready<io::Result<Response<Body>>> {
            panic!("foreign rollback must refuse before any provider request");
        },
    );
    let client =
        AgentSandboxClient::new(kube::Client::new(service, "cma-test"), config, "fixture").unwrap();
    let allocation = CreateAllocation {
        sandbox_id: "sandbox".into(),
        allocation_id: "allocation".into(),
        operation_id: "operation".into(),
        originating_fence: 1,
        runtime_generation: 7,
    };
    let rollback = CreateAllocationRollback {
        allocation: allocation.clone(),
        owner_member: "successor".into(),
        owner_epoch: 2,
        write_fence: 2,
        action_key: "fence-fixture".into(),
        original_runtime: None,
        native_claim: None,
    };
    let post = AllocationPost {
        allocation,
        scope: client.scope.clone(),
        namespace: client.config.namespace.clone(),
        resource: AllocationResource::Sandbox,
        name: "controller".into(),
        request_digest: "digest".into(),
    };
    let journal = Journal::default();
    for change in [
        "resource",
        "scope",
        "namespace",
        "sandbox",
        "allocation",
        "operation",
        "fence",
        "generation",
        "name",
    ] {
        let mut post = post.clone();
        match change {
            "resource" => post.resource = AllocationResource::Claim,
            "scope" => {
                post.scope = crate::HomeVolumeScope::from_authority("fixture", &["other"]).unwrap()
            }
            "namespace" => post.namespace = "other".into(),
            "sandbox" => post.allocation.sandbox_id = "other".into(),
            "allocation" => post.allocation.allocation_id = "other".into(),
            "operation" => post.allocation.operation_id = "other".into(),
            "fence" => post.allocation.originating_fence = 2,
            "generation" => post.allocation.runtime_generation = 8,
            "name" => post.name = "Invalid Name".into(),
            _ => unreachable!(),
        }
        let record = RecordedAllocationPost {
            post,
            object: None,
            claim_cleanup: None,
            refused: false,
        };
        assert!(
            matches!(
                client.finalize_create_controller(&rollback, &journal, &record, None).await,
                Err(cma_sandbox_contract::error::AdapterError::Rejected(message))
                    if message == "Create rollback belongs to another provider allocation"
            ),
            "{change}"
        );
    }
}

#[tokio::test]
async fn rollback_rereads_the_original_post_and_refused_row() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    let provider = Arc::new(Provider::default());
    let journal = Arc::new(Journal::default());
    let gets = Arc::new(AtomicUsize::new(0));
    let service = tower::service_fn({
        let provider = provider.clone();
        let journal = journal.clone();
        let gets = gets.clone();
        move |request: Request<Body>| {
            if request.method() == Method::GET && gets.fetch_add(1, SeqCst) == 2 {
                journal.record.lock().unwrap().as_mut().unwrap().refused = false;
            }
            provider_response(provider.clone(), request)
        }
    });
    let client = AgentSandboxClient::new(
        kube::Client::new(service, "cma-test"),
        crate::agent_sandbox::native::tests::config(),
        "fixture",
    )
    .unwrap();
    let rollback = CreateAllocationRollback {
        allocation: CreateAllocation {
            sandbox_id: "sandbox".into(),
            allocation_id: "allocation".into(),
            operation_id: "operation".into(),
            originating_fence: 1,
            runtime_generation: 7,
        },
        owner_member: "successor".into(),
        owner_epoch: 2,
        write_fence: 2,
        action_key: "fence-fixture".into(),
        original_runtime: None,
        native_claim: None,
    };
    let mut record = RecordedAllocationPost {
        post: AllocationPost {
            allocation: rollback.allocation.clone(),
            scope: client.scope.clone(),
            namespace: client.config.namespace.clone(),
            resource: AllocationResource::Sandbox,
            name: "controller".into(),
            request_digest: "digest".into(),
        },
        object: None,
        claim_cleanup: None,
        refused: true,
    };
    journal.closed.store(true, SeqCst);
    *journal.record.lock().unwrap() = Some(record.clone());
    assert!(client
        .finalize_create_allocation(&rollback, journal.as_ref())
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        *provider.calls.lock().unwrap(),
        [Method::GET, Method::GET, Method::GET]
    );

    record.refused = false;
    record.object = Some(AllocationObject {
        uid: "uid".into(),
        resource_version: "7".into(),
    });
    for (change, expected) in [
        ("same", true),
        ("new version", true),
        ("other post", false),
        ("other uid", false),
        ("missing object", false),
        ("missing row", false),
    ] {
        let mut current = record.clone();
        match change {
            "new version" => current.object.as_mut().unwrap().resource_version = "8".into(),
            "other post" => current.post.request_digest = "other".into(),
            "other uid" => current.object.as_mut().unwrap().uid = "other".into(),
            "missing object" => current.object = None,
            _ => {}
        }
        *journal.record.lock().unwrap() = (change != "missing row").then_some(current);
        assert_eq!(
            client
                .current_fenced_controller(&rollback, journal.as_ref(), &record, "uid")
                .await
                .unwrap(),
            expected,
            "{change}",
        );
    }
}

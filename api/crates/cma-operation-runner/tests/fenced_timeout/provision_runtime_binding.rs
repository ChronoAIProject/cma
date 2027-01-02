use std::sync::Mutex;

use cma_operation_runner::fenced_timeout::provision_runtime_binding::{
    bind_provision_runtime, ProvisionRuntimeBindingPort,
};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_runtime_wire::runtime_status::RuntimeStatus;
use cma_sandbox_domain::runtime_binding::RuntimeBinding;

#[derive(Debug, PartialEq, Eq)]
struct Parent {
    revision: u64,
    runtime: Option<RuntimeBinding>,
    high_water: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Failure {
    Provider(u64),
    Missing,
    StaleFence,
    RetryAfter(u64),
}

struct Effects<'a> {
    original_request: &'a (String, u64),
    status: Result<Option<RuntimeStatus>, u64>,
    save: Result<(), Failure>,
    calls: Mutex<Vec<&'static str>>,
}

impl ProvisionRuntimeBindingPort for Effects<'_> {
    type Request = (String, u64);
    type Parent = Parent;
    type ProviderError = u64;
    type Error = Failure;

    async fn status(
        &self,
        request: &Self::Request,
        handle: &RuntimeHandle,
    ) -> Result<Option<RuntimeStatus>, u64> {
        assert!(std::ptr::eq(request, self.original_request));
        assert_eq!(request.1, 11);
        assert_eq!(handle.0, "handle/returned");
        self.calls.lock().unwrap().push("status");
        self.status.clone()
    }

    fn provider_failure(&self, error: u64) -> Failure {
        self.calls.lock().unwrap().push("provider failure");
        Failure::Provider(error)
    }

    fn missing_status(&self) -> Failure {
        self.calls.lock().unwrap().push("missing");
        Failure::Missing
    }

    fn bound_at(&self) -> String {
        self.calls.lock().unwrap().push("clock");
        "2027-01-02T03:04:05.006Z".into()
    }

    fn apply(&self, parent: &mut Parent, binding: RuntimeBinding, high_water: u64) {
        self.calls.lock().unwrap().push("bind");
        parent.runtime = Some(binding);
        parent.high_water = high_water;
    }

    async fn save(&self, parent: &mut Parent) -> Result<(), Failure> {
        self.calls.lock().unwrap().push("save");
        assert_eq!(parent, &expected_parent(3));
        parent.revision += 1;
        self.save.clone()
    }
}

fn expected_parent(revision: u64) -> Parent {
    Parent {
        revision,
        high_water: 17,
        runtime: Some(RuntimeBinding {
            boot_id: Some("0123456789abcdef0123456789abcdef".into()),
            runtime_id: "handle/returned".into(),
            runtime_version: "pinned-image".into(),
            provision_generation: Some(17),
            bound_at: "2027-01-02T03:04:05.006Z".into(),
        }),
    }
}

fn status() -> RuntimeStatus {
    RuntimeStatus {
        agent_browser: false,
        agent_filesystem: false,
        agent_attachment_upload: false,
        agent_skill_install: false,
        agent_skill_upgrade: false,
        agent_model_catalog: false,
        exact_github_credential_route: false,
        github_repository_scope: false,
        sandbox_id: "original sandbox".into(),
        generation: 11,
        home_identity: "A".repeat(43),
        boot_id: "0123456789abcdef0123456789abcdef".into(),
        installation_ready: false,
        credential_ready: false,
        restore_pending: false,
        agent_processes: 0,
        owner_watermark: None,
    }
}

#[tokio::test]
async fn post_pod_binding_reads_before_sampling_and_returns_only_the_saved_parent() {
    let original_request = ("original sandbox".to_owned(), 11);
    let write = &["status", "clock", "bind", "save"][..];
    for (read, save, expected, calls) in [
        (
            Err(41),
            Ok(()),
            Err(Failure::Provider(41)),
            &["status", "provider failure"][..],
        ),
        (
            Ok(None),
            Ok(()),
            Err(Failure::Missing),
            &["status", "missing"][..],
        ),
        (
            Ok(Some(status())),
            Err(Failure::StaleFence),
            Err(Failure::StaleFence),
            write,
        ),
        (
            Ok(Some(status())),
            Err(Failure::RetryAfter(250)),
            Err(Failure::RetryAfter(250)),
            write,
        ),
        (Ok(Some(status())), Ok(()), Ok(expected_parent(4)), write),
    ] {
        let effects = Effects {
            original_request: &original_request,
            status: read,
            save,
            calls: Mutex::new(Vec::new()),
        };
        let parent = Parent {
            revision: 3,
            runtime: None,
            high_water: 9,
        };
        let actual = bind_provision_runtime(
            &effects,
            &original_request,
            RuntimeHandle("handle/returned".into()),
            "pinned-image".into(),
            17,
            parent,
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(effects.calls.into_inner().unwrap(), calls);
    }
}

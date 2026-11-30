use super::super::{
    fixture::{prefix, Fixture},
    selection_read_tests,
    tests::{request, spec},
    NativePoolTarget,
};
use super::*;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Mutex,
};

#[derive(Default)]
pub(in crate::agent_sandbox::pool) struct Admission {
    blocked: Mutex<bool>,
    completions: Mutex<Vec<bool>>,
    released: Mutex<Vec<String>>,
    target_attempts: AtomicUsize,
    audit_enabled: AtomicBool,
    marker_enabled: AtomicBool,
    markers: Mutex<Vec<(String, String)>>,
    reject_audit_append: AtomicBool,
    audit_steps: Mutex<Vec<(String, String)>>,
}

impl Admission {
    pub(in crate::agent_sandbox::pool) fn released(&self) -> Vec<String> {
        self.released.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl NativePoolAdmissionFence for Admission {
    fn dispatch_audit_mode(&self) -> Option<NativePoolAuditMode> {
        self.audit_enabled.load(Ordering::Relaxed).then(|| {
            if self.marker_enabled.load(Ordering::Relaxed) {
                NativePoolAuditMode::Marker
            } else {
                NativePoolAuditMode::Audit
            }
        })
    }

    async fn append_dispatch_audit(
        &self,
        _: &str,
        _: &str,
        request: &NativePoolAuditRequest,
    ) -> Result<()> {
        if self.reject_audit_append.load(Ordering::Relaxed) {
            return Err(crate::AdapterError::Unavailable(
                "fixture append unavailable".into(),
            ));
        }
        assert!(!request.name.is_empty());
        assert_eq!(request.request_digest.len(), 64);
        if let Some(marker) = &request.marker {
            assert_ne!(request.audit_id, marker.id);
            self.markers
                .lock()
                .unwrap()
                .push((marker.id.clone(), marker.checkpoint.clone()));
        }
        self.audit_steps
            .lock()
            .unwrap()
            .push(("append".into(), request.audit_id.clone()));
        Ok(())
    }

    async fn finish_dispatch_send(&self, _: &str, _: &str, audit_id: &str, _: i64) -> Result<()> {
        self.audit_steps
            .lock()
            .unwrap()
            .push(("finished".into(), audit_id.into()));
        Ok(())
    }

    async fn seal_dispatch_audit(&self, _: &str, _: &str, sequence: i64) -> Result<()> {
        self.audit_steps
            .lock()
            .unwrap()
            .push(("sealed".into(), sequence.to_string()));
        Ok(())
    }
    async fn reserve(&self, _: &NativePoolAllocation<'_>) -> Result<String> {
        if *self.blocked.lock().unwrap() {
            return Err(crate::AdapterError::Unavailable("held".into()));
        }
        Ok("permit".into())
    }
    async fn reserve_target(&self, config_sha256: &str) -> Result<String> {
        if *self.blocked.lock().unwrap() {
            return Err(crate::AdapterError::Unavailable("held".into()));
        }
        let attempt = self.target_attempts.fetch_add(1, Ordering::Relaxed);
        Ok(format!("{config_sha256}:{attempt}"))
    }
    async fn selected(&self, _: &str, _: &NativePoolBinding) -> Result<()> {
        unreachable!()
    }
    async fn release(&self, permit: &str) -> Result<()> {
        self.released.lock().unwrap().push(permit.into());
        Ok(())
    }
    async fn claimed(
        &self,
        _: &NativePoolAllocation<'_>,
        _: &NativePoolBinding,
        permit: Option<&str>,
    ) -> Result<()> {
        self.completions.lock().unwrap().push(permit.is_some());
        Ok(())
    }
    async fn close_for_retirement(&self, _: &NativePoolBinding) -> Result<bool> {
        *self.blocked.lock().unwrap() = true;
        Ok(true)
    }
    async fn retirement_closed(&self, _: &NativePoolBinding) -> Result<bool> {
        Ok(*self.blocked.lock().unwrap())
    }
}

mod markers;

fn auditable_client(fixture: &Fixture, admission: &Arc<Admission>) -> AgentSandboxPools {
    let inner = fixture.kubernetes.clone();
    let recorded = admission.clone();
    let service = tower::service_fn(move |request: http::Request<kube::client::Body>| {
        if matches!(*request.method(), http::Method::POST | http::Method::PATCH) {
            let audit_id = request.headers()["audit-id"].to_str().unwrap();
            recorded
                .audit_steps
                .lock()
                .unwrap()
                .push(("wire".into(), audit_id.into()));
        }
        let inner = inner.clone();
        async move { inner.send(request).await }
    });
    let mut pools = AgentSandboxPools::new(
        kube::Client::new(service, "cma-test"),
        fixture.client.config.clone(),
    );
    admission.audit_enabled.store(true, Ordering::Relaxed);
    pools.set_admission(admission.clone());
    pools
}

#[tokio::test]
async fn dispatch_audit_records_before_wire_and_seals_a_lost_response() {
    let fixture = Fixture::new().await;
    let admission = Arc::new(Admission::default());
    let pools = auditable_client(&fixture, &admission);
    fixture
        .state
        .lock()
        .unwrap()
        .timeout_after_write
        .push(format!("POST {}/sandboxtemplates", prefix()));
    pools.configure(&spec(), 0).await.unwrap();
    let steps = admission.audit_steps.lock().unwrap();
    assert_eq!(steps.len(), 7);
    for mutation in steps[..6].chunks_exact(3) {
        let id = &mutation[0].1;
        assert!(uuid::Uuid::parse_str(id).is_ok());
        assert_eq!(
            mutation,
            [
                ("append".into(), id.clone()),
                ("wire".into(), id.clone()),
                ("finished".into(), id.clone())
            ]
        );
    }
    assert_ne!(steps[0].1, steps[3].1);
    assert_eq!(steps[6], ("sealed".into(), "2".into()));
    assert!(admission.released().is_empty());
    assert!(admission.markers.lock().unwrap().is_empty());
}

#[tokio::test]
async fn unavailable_dispatch_audit_append_never_reaches_provider() {
    let fixture = Fixture::new().await;
    let admission = Arc::new(Admission::default());
    let pools = auditable_client(&fixture, &admission);
    admission.reject_audit_append.store(true, Ordering::Relaxed);
    assert!(pools.configure(&spec(), 0).await.is_err());
    assert!(admission.audit_steps.lock().unwrap().is_empty());
    assert!(admission.released().is_empty());
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));
}

#[tokio::test]
async fn native_pool_admission_blocks_cold_selection_before_provider_io() {
    let fixture = Fixture::new().await;
    let mut client = fixture.client.clone();
    let spec = selection_read_tests::spec();
    let (request, home) = selection_read_tests::request(&spec);
    let admission = Arc::new(Admission::default());
    *admission.blocked.lock().unwrap() = true;
    client.set_admission(admission);

    assert!(matches!(
        client.select_runtime(&request, &spec.image, &home).await,
        Err(crate::AdapterError::Unavailable(message)) if message == "held"
    ));
    assert!(fixture.state.lock().unwrap().calls.is_empty());
}

#[tokio::test]
async fn native_pool_admission_blocks_claim_dispatch_and_settles_exact_replay() {
    let fixture = Fixture::new().await;
    let mut client = fixture.client.clone();
    let pool = client.configure(&spec(), 0).await.unwrap().binding;
    let request = request(pool);
    let admission = Arc::new(Admission::default());
    *admission.blocked.lock().unwrap() = true;
    client.set_admission(admission.clone());

    assert!(client.claim(&request).await.is_err());
    assert!(!fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .any(|(call, _)| { call.starts_with("POST ") && call.ends_with("/sandboxclaims") }));
    *admission.blocked.lock().unwrap() = false;
    let claim = client.claim(&request).await.unwrap();
    *admission.blocked.lock().unwrap() = true;
    assert_eq!(client.claim(&request).await.unwrap(), claim);
    assert_eq!(*admission.completions.lock().unwrap(), [true, false]);
}

#[tokio::test]
async fn native_pool_admission_retains_a_lost_claim_dispatch_after_readback() {
    let fixture = Fixture::new().await;
    let mut client = fixture.client.clone();
    let pool = client.configure(&spec(), 0).await.unwrap().binding;
    let request = request(pool);
    let admission = Arc::new(Admission::default());
    client.set_admission(admission.clone());
    fixture.lost("POST", "sandboxclaims");
    let first = client.claim(&request).await.unwrap();
    assert_eq!(client.claim(&request).await.unwrap(), first);
    assert_eq!(*admission.completions.lock().unwrap(), [false, false]);
}

#[tokio::test]
async fn claim_timeout_keeps_the_original_dispatch_permit() {
    let fixture = Fixture::new().await;
    let mut client = fixture.client.clone();
    let binding = client.configure(&spec(), 0).await.unwrap().binding;
    let request = request(binding);
    let admission = Arc::new(Admission::default());
    client.set_admission(admission.clone());
    let write = format!("POST {}/sandboxclaims", prefix());
    fixture
        .state
        .lock()
        .unwrap()
        .timeout_after_write
        .push(write.clone());

    let claim = client.claim(&request).await.unwrap();
    assert_eq!(
        fixture.row("sandboxclaims", &claim.name)["metadata"]["uid"],
        claim.uid
    );
    assert_eq!(client.claim(&request).await.unwrap(), claim);
    let state = fixture.state.lock().unwrap();
    assert!(state.timeout_after_write.is_empty());
    assert_eq!(
        state
            .calls
            .iter()
            .filter(|(call, _)| call == &write)
            .count(),
        1
    );
    assert_eq!(*admission.completions.lock().unwrap(), [false, false]);
}

#[tokio::test]
async fn fenced_target_timeout_keeps_the_original_dispatch_permit() {
    let fixture = Fixture::new().await;
    let mut client = fixture.client.clone();
    let binding = client.configure(&spec(), 0).await.unwrap().binding;
    let admission = Arc::new(Admission::default());
    client.set_admission(admission.clone());
    let write = format!("PATCH {}/sandboxwarmpools/{}", prefix(), binding.name);
    fixture
        .state
        .lock()
        .unwrap()
        .timeout_after_write
        .push(write.clone());
    let target = NativePoolTarget {
        target_id: format!("wp_{}", "a".repeat(64)),
        revision: 1,
        replicas: 0,
    };

    let observed = client.resize_fenced(&binding, &target).await.unwrap();
    assert_eq!(observed.desired_replicas, 0);
    assert_eq!(
        client.resize_fenced(&binding, &target).await.unwrap(),
        observed
    );
    let state = fixture.state.lock().unwrap();
    assert!(state.timeout_after_write.is_empty());
    assert_eq!(
        state
            .calls
            .iter()
            .filter(|(call, _)| call == &write)
            .count(),
        1
    );
    assert!(admission.released().is_empty());
}

#[tokio::test]
async fn configure_timeouts_keep_the_original_dispatch_permit_and_reads_recover() {
    let fixture = Fixture::new().await;
    let mut client = fixture.client.clone();
    let admission = Arc::new(Admission::default());
    client.set_admission(admission.clone());
    let writes = [
        format!("POST {}/sandboxtemplates", prefix()),
        format!("POST {}/sandboxwarmpools", prefix()),
    ];
    fixture
        .state
        .lock()
        .unwrap()
        .timeout_after_write
        .extend(writes.clone());

    let status = client.configure(&spec(), 0).await.unwrap();
    assert!(admission.released().is_empty());
    let template_read = format!(
        "{}/sandboxtemplates/{}",
        prefix(),
        status.binding.template_name
    );
    let (unavailable, response) = super::super::read_fixture::failure(503);
    {
        let mut state = fixture.state.lock().unwrap();
        assert!(state.timeout_after_write.is_empty());
        for write in writes {
            assert_eq!(
                state
                    .calls
                    .iter()
                    .filter(|(call, _)| call == &write)
                    .count(),
                1
            );
        }
        state.calls.clear();
        state
            .read_replies
            .push_back((template_read.clone(), unavailable, response));
    }
    assert_eq!(client.inventory().await.unwrap(), [status]);
    let read = format!("GET {template_read}");
    let state = fixture.state.lock().unwrap();
    assert!(state.read_replies.is_empty());
    assert_eq!(
        state.calls.iter().filter(|(call, _)| call == &read).count(),
        2
    );
}

#[tokio::test]
async fn native_pool_admission_fences_target_configuration_and_both_resize_paths() {
    let fixture = Fixture::new().await;
    let mut client = fixture.client.clone();
    let spec = spec();
    let binding = client.configure(&spec, 0).await.unwrap().binding;
    let plan = client.plan(&spec).unwrap();
    let target = super::super::NativePoolTarget {
        target_id: format!("wp_{}", "a".repeat(64)),
        revision: 1,
        replicas: 0,
    };
    let admission = Arc::new(Admission::default());
    client.set_admission(admission.clone());
    fixture.state.lock().unwrap().calls.clear();
    *admission.blocked.lock().unwrap() = true;
    assert!(client.configure_planned(&plan, 0).await.is_err());
    assert!(client.resize(&binding, 1).await.is_err());
    assert!(client.resize_fenced(&binding, &target).await.is_err());
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));

    *admission.blocked.lock().unwrap() = false;
    fixture.lost("PATCH", "sandboxwarmpools");
    assert_eq!(
        client
            .resize_fenced(&binding, &target)
            .await
            .unwrap()
            .desired_replicas,
        0
    );
    assert!(admission.released.lock().unwrap().is_empty());
    let next = super::super::NativePoolTarget {
        revision: 2,
        ..target
    };
    assert_eq!(
        client
            .resize_fenced(&binding, &next)
            .await
            .unwrap()
            .desired_replicas,
        0
    );
    assert_eq!(
        admission.released(),
        [format!("{}:1", binding.config_sha256)]
    );
}

#[tokio::test]
async fn native_pool_admission_keeps_partial_configure_after_a_later_read_fails() {
    let fixture = Fixture::new().await;
    let mut client = fixture.client.clone();
    let spec = spec();
    let digest = client.plan(&spec).unwrap().config_sha256;
    let admission = Arc::new(Admission::default());
    client.set_admission(admission.clone());
    let (status, response) = super::super::read_fixture::failure(403);
    fixture.state.lock().unwrap().read_replies.push_back((
        format!(
            "{}/sandboxwarmpools/{}",
            super::super::fixture::prefix(),
            super::super::model::pool_name(&digest)
        ),
        status,
        response,
    ));

    assert!(client.configure(&spec, 0).await.is_err());
    assert!(admission.released().is_empty());
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .rows
        .keys()
        .any(|path| path.contains("/sandboxtemplates/")));
    let status = client.configure(&spec, 0).await.unwrap();
    assert_eq!(status.binding.config_sha256, digest);
    assert_eq!(admission.released(), [format!("{digest}:1")]);
}

use super::super::{
    fixture::Fixture,
    selection_read_tests,
    tests::{request, spec},
};
use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};

#[derive(Default)]
pub(in crate::agent_sandbox::pool) struct Admission {
    blocked: Mutex<bool>,
    completions: Mutex<Vec<bool>>,
    released: Mutex<Vec<String>>,
    target_attempts: AtomicUsize,
}

impl Admission {
    pub(in crate::agent_sandbox::pool) fn released(&self) -> Vec<String> {
        self.released.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl NativePoolAdmissionFence for Admission {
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

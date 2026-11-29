use super::super::{
    fixture::Fixture,
    selection_read_tests,
    tests::{request, spec},
};
use super::*;
use std::sync::Mutex;

#[derive(Default)]
struct Admission {
    blocked: Mutex<bool>,
    completions: Mutex<Vec<bool>>,
}

#[async_trait::async_trait]
impl NativePoolAdmissionFence for Admission {
    async fn reserve(&self, _: &NativePoolAllocation<'_>) -> Result<String> {
        if *self.blocked.lock().unwrap() {
            return Err(crate::AdapterError::Unavailable("held".into()));
        }
        Ok("permit".into())
    }
    async fn selected(&self, _: &str, _: &NativePoolBinding) -> Result<()> {
        unreachable!()
    }
    async fn release(&self, _: &str) -> Result<()> {
        unreachable!()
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
        unreachable!()
    }
    async fn retirement_closed(&self, _: &NativePoolBinding) -> Result<bool> {
        unreachable!()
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

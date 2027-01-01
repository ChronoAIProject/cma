use crate::hosted::live::memory::lifecycle_tests::{bootstrap_request, fixture, open_request};
use crate::{AdapterError, SandboxAdapter};

#[tokio::test]
async fn v4_hosted_invalid_launch_does_not_displace_open_authority() {
    let (adapter, backend, handle, receiver) = fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "launch-preflight"))
        .await
        .unwrap();
    let mut original = open_request(&receiver, "launch-preflight");
    let before = backend.snapshot(&handle).await.unwrap();
    for fault in ["invalid name", "HOME", "program"] {
        let mut invalid = original.clone();
        invalid.authority_fence = 8;
        let launch = &mut invalid.request.launch;
        if fault == "program" {
            launch.program.clear();
        } else {
            launch.env.insert(fault.into(), "/wrong-home".into());
        }
        assert!(matches!(
            adapter.open_agent_complete(&handle, &invalid).await,
            Err(AdapterError::Rejected(_))
        ));
        assert_eq!(backend.snapshot(&handle).await.unwrap(), before);
    }
    original.authority_fence = 2;
    adapter
        .open_agent_complete(&handle, &original)
        .await
        .unwrap();
    original.authority_fence = 1;
    original.request.launch.program.clear();
    assert_eq!(
        adapter.open_agent_complete(&handle, &original).await,
        Err(AdapterError::StaleFence { current_fence: 2 })
    );
}

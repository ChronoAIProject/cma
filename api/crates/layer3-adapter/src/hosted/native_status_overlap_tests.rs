use super::*;

#[tokio::test]
async fn native_status_opens_and_reuses_its_connection_while_startup_is_held() {
    let fixture = fixture().await;
    fixture
        .state
        .hold_open_response
        .store(true, Ordering::SeqCst);
    let startup = open_complete(&fixture);
    tokio::pin!(startup);
    tokio::select! {
        result = &mut startup => panic!("startup finished before its reply was released: {result:?}"),
        () = received(&fixture, 1) => {}
    }
    {
        let requests = fixture.state.requests.lock().unwrap();
        assert!(requests[0].starts_with(&format!(
            "POST {} ",
            crate::wire::v4::OPEN_AGENT_COMPLETE_PATH
        )));
    }
    let request = crate::RuntimeStatusRequest {
        sandbox_id: "sandbox-one".into(),
        generation: 1,
        home_identity: "a".repeat(43),
    };
    for _ in 0..2 {
        let response = tokio::time::timeout(
            Duration::from_secs(2),
            fixture
                .transport
                .exchange(&handle(), RequestFrame::RuntimeStatus(request.clone())),
        )
        .await
        .expect("status must finish while the OpenComplete response is held")
        .unwrap();
        assert!(matches!(response, ResponseFrame::RuntimeStatus(_)));
        assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 2);
    }
    assert_eq!(fixture.state.requests.lock().unwrap().len(), 3);
    fixture
        .state
        .hold_open_response
        .store(false, Ordering::SeqCst);
    let receipt = tokio::time::timeout(Duration::from_secs(2), startup)
        .await
        .expect("startup must complete after its reply is released")
        .unwrap();
    assert!(matches!(receipt, HostedMutationReceipt::OpenComplete(_)));
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}

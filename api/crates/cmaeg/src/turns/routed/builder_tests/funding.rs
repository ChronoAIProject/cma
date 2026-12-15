use super::*;

#[tokio::test]
async fn preparation_refuses_a_proved_sandbox_funding_402() {
    let setup = Setup::with_request(
        supported(),
        fixture::request(fixture::targets, fixture::custom(None)),
    )
    .await;
    let http = HttpServer::start().await;
    let builder = builder(&http);
    let current = setup.current.channel.lock().unwrap().clone();
    let cases = super::super::provider_start_tests::funding_text_cases();
    let count = cases.len();
    for (body, valid) in cases {
        {
            let mut memory = http.memory.lock().unwrap();
            memory.config.conversation_status = 402;
            memory.config.conversation_problem = Some(body.to_string());
        }
        let outcome = builder
            .prepare_outcome_at_generation(&setup.plan, setup.target(), &current, None)
            .await;
        if valid {
            assert!(matches!(outcome, Ok(PrepareOutcome::Refused { code })
                if code == "sandbox_funding_restricted"));
        } else {
            assert!(matches!(outcome, Err(ExecutionError::Unavailable)));
        }
    }
    assert_eq!(http.seen().len(), count);
    assert!(http.seen().iter().all(|request| request.method == "PUT"));
}

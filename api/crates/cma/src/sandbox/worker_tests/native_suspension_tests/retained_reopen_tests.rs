use super::*;

#[tokio::test]
async fn retained_batch_result_from_a_replaced_process_is_refused() {
    let original = SandboxWorker::retained_reopen_agent_fixture().await;
    SandboxWorker::verify_retained_batch_retry_fixture(&original, true).await;
}

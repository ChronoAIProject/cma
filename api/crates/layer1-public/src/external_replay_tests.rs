//! The composed public API owns the tests that require a native capture or a separate client.

#[tokio::test]
#[ignore = "requires the pinned native four-command capture and browser completion signal"]
async fn native_operations_survive_public_replay_and_browser_reload() {
    crate::agent_v2::operation_replay_tests::replay_native_operations_in_browser().await;
}

#[tokio::test]
#[ignore = "requires output captured from the isolated pinned native command proof"]
async fn native_output_roundtrips_through_durable_storage_and_public_agui() {
    crate::agui::tests::replay_native_output_through_agui().await;
}

#[tokio::test]
#[ignore = "loopback fixture for the typed SDK legacy Responses compatibility test"]
async fn legacy_responses_compat_server() {
    crate::responses::output_compat_tests::fixture::serve_legacy_responses_fixture().await;
}

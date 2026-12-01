use super::context_overlap_fixture::StartupPrompt;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn startup_write_readback_requires_exact_evidence_and_current_custody() {
    super::context_overlap_fixture::exercise_startup_write_readback().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_failed_startup_settles_exact_custody_atomically() {
    for prompt in [
        StartupPrompt::Api,
        StartupPrompt::None,
        StartupPrompt::Trigger,
        StartupPrompt::Onboarding,
    ] {
        super::fixture_models::exercise_failed_startup(false, prompt).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn c3_failed_startup_replays_only_after_confirmed_readback() {
    super::fixture_models::exercise_failed_startup(true, StartupPrompt::Api).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_sign_in_reaches_durable_reads_before_authentication_completes() {
    super::sign_in_tests::exercise_startup_sign_in(false, false, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_sign_in_reaches_durable_reads_before_authentication_completes() {
    super::sign_in_tests::exercise_startup_sign_in(false, false, true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_timeout_preserves_visible_challenge_and_cleanup_intent() {
    super::sign_in_tests::exercise_startup_sign_in(true, false, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_startup_timeout_preserves_visible_challenge_and_cleanup_intent() {
    super::sign_in_tests::exercise_startup_sign_in(true, true, true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn first_prompt_attached_before_sign_in_notice_preserves_both_logs() {
    super::startup_publication_tests::first_prompt_attached_before_sign_in_notice_preserves_both_logs().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_reattachment_records_over_buffer_limit_admitted_output() {
    super::sign_in_tests::exercise_retained_output_replay().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn settings_survive_reattachment_with_original_profile_and_open_receipt() {
    super::settings_replay_tests::exercise_settings_replay().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_open_complete_lost_reply_one_session() {
    super::settings_replay_tests::exercise_lost_open_reply().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_delete_during_open_never_resurrects() {
    super::settings_replay_tests::exercise_delete_during_open().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_corrupt_attachment_does_not_starve_later_agents() {
    super::settings_replay_tests::exercise_corrupt_attachment().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_reconcile_replaces_unowned_recording_and_keeps_current_recording() {
    super::settings_replay_tests::exercise_unowned_recording().await;
}

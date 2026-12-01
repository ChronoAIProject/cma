use super::retiring_runtime_capture::exercise_restart_seal;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn already_stripped_and_paused_native_parent_preserves_restart_through_seal() {
    for segmented in [false, true] {
        // The original home remains authoritative after a provider binding is
        // stripped or the Sandbox has a retained suspended runtime.
        exercise_restart_seal(segmented, false, true, false).await;
        exercise_restart_seal(segmented, false, false, true).await;
    }
}

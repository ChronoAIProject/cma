use super::retiring_runtime_non_native::assert_uncovered_runtime_refuses_retirement;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn non_native_retirement_without_release_authority_preserves_accepted_delete() {
    for segmented in [false, true] {
        assert_uncovered_runtime_refuses_retirement(segmented, true).await;
    }
}

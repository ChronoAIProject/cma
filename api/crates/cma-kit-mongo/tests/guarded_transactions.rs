#[path = "../src/guarded_mongo_tests.rs"]
mod cases;

mod guarded {
    mod mongo_tests {
        use crate::cases;

        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
        async fn mongo_admission_filter_binds_the_prior_lease_status_and_revision() {
            cases::mongo_admission_filter_binds_the_prior_lease_status_and_revision().await;
        }

        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
        async fn mongo_transition_checks_fence_before_status_and_receipt() {
            cases::mongo_transition_checks_fence_before_status_and_receipt().await;
        }

        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
        async fn mongo_transition_checks_lease_and_deadline_in_the_terminal_update() {
            cases::mongo_transition_checks_lease_and_deadline_in_the_terminal_update().await;
        }

        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
        async fn mongo_transition_requires_a_scalar_integer_fence() {
            cases::mongo_transition_requires_a_scalar_integer_fence().await;
        }

        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
        async fn mongo_side_writes_require_current_generation_and_live_status() {
            cases::mongo_side_writes_require_current_generation_and_live_status().await;
        }

        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
        async fn mongo_metadata_write_binds_nested_generation_and_caller_predicates() {
            cases::mongo_metadata_write_binds_nested_generation_and_caller_predicates().await;
        }

        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
        async fn mongo_preemption_replaces_lease_and_rolls_back_with_the_transaction() {
            cases::mongo_preemption_replaces_lease_and_rolls_back_with_the_transaction().await;
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
        async fn mongo_preemption_cannot_replace_a_concurrently_advanced_fence() {
            cases::mongo_preemption_cannot_replace_a_concurrently_advanced_fence().await;
        }
    }
}

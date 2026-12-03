use super::*;
use std::sync::atomic::AtomicUsize;

mod finality;
mod held;
mod receiver;
mod refusal;
mod setup;

use finality::fenced_retirement_finality;
pub(super) use held::fenced_delete_during_reopen;
pub(in crate::sandbox::worker_tests::native_suspension_tests) use receiver::reopen_worker;
use receiver::ReopenReceiver;
pub(super) use refusal::fenced_refused_reopen_then_retire;
use setup::{fenced_reopen_with_provider, mongo_hierarchy};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_delete_fences_a_silent_inflight_reopen_and_competing_worker() {
    fenced_delete_during_reopen(false).await;
}

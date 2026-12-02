use super::SandboxWorker;

mod conversations;
mod home_recovery;
#[path = "../native_pause_revive.rs"]
pub(in crate::sandbox) mod native_pause_revive;
mod pause;
mod publish_active;
#[cfg(test)]
mod queue;
pub(in crate::sandbox) mod reopen_output;
pub(in crate::sandbox) mod reopen_owned;
mod reopen_publisher;
mod reopen_refusal;
pub(in crate::sandbox) mod support;
mod tombstones;
mod unpublished_recovery;

#[cfg(test)]
pub(in crate::sandbox) fn register_numbered_pause_revive_fixture(
    harness: &crate::sandbox::worker_tests::harness::Harness,
) {
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use std::sync::Arc;

    harness.register_numbered_fixture_operation(
        MajorOpKind::PauseSandbox,
        Arc::new(pause::NumberedPauseFixture),
    );
    harness.register_numbered_fixture_operation(
        MajorOpKind::ReviveSandbox,
        Arc::new(support::NumberedReviveFixture),
    );
}

pub(in crate::sandbox) use conversations::DispatchedRetainedReopen;

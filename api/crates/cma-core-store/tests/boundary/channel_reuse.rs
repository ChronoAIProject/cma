use cma_core_store::sandbox_transactions::channel_reuse::rules::{
    require_reuse_quiescence, ReuseQuiescenceError,
};

#[test]
fn reuse_setup_preserves_failure_and_current_status() {
    use cma_sandbox_domain::status::SandboxStatus;

    assert_eq!(
        require_reuse_quiescence(SandboxStatus::Active, Ok::<_, &str>(false)),
        Ok(())
    );
    assert_eq!(
        require_reuse_quiescence(SandboxStatus::Active, Ok::<_, &str>(true)),
        Err(ReuseQuiescenceError::PendingSetup {
            status: SandboxStatus::Active,
        })
    );
    assert_eq!(
        require_reuse_quiescence(SandboxStatus::Rotating, Err("session read failed")),
        Err(ReuseQuiescenceError::Driver("session read failed"))
    );
}

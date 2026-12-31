#[test]
fn only_pause_and_revive_completions_need_forward_write_custody() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        forward_publication, ForwardPublication,
    };
    use cma_sandbox_domain::status::SandboxStatus::{Active, Paused, Pausing, Reviving};

    assert!(matches!(
        forward_publication(Pausing, Paused),
        Some(ForwardPublication::Pause)
    ));
    assert!(matches!(
        forward_publication(Reviving, Active),
        Some(ForwardPublication::Revive)
    ));
    assert!(forward_publication(Pausing, Active).is_none());
    assert!(forward_publication(Reviving, Paused).is_none());
    assert!(forward_publication(Reviving, Reviving).is_none());
}

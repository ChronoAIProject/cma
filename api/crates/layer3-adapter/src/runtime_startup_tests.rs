use super::*;
use crate::AdapterError;

#[test]
fn startup_hold_is_content_free_and_preserves_loss_semantics_and_context() {
    for (class, label) in [
        (
            RuntimeStartupFailureClass::ExitedBeforeServing,
            "exited_before_serving",
        ),
        (RuntimeStartupFailureClass::OutOfMemory, "out_of_memory"),
        (RuntimeStartupFailureClass::Terminated, "terminated"),
    ] {
        let failure = RuntimeStartupFailure::new(class, 3);
        assert_eq!(class.as_str(), label);
        let error = AdapterError::RuntimeStartupHold(failure);
        assert!(error.is_runtime_loss());
        assert_eq!(error.clone().context("unretained runtime text"), error);
        assert_eq!(
            error.to_string(),
            format!("runtime startup hold: {label}; consecutive=3")
        );
    }
}

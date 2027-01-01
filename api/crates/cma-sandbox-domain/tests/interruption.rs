use cma_sandbox_domain::interruption::{SandboxInterruption, SandboxInterruptionCause};
use cma_sandbox_domain::SandboxModelError;
use serde_json::json;

#[test]
fn retained_interruption_requires_valid_time_and_positive_limit() {
    let original = json!({
        "cause": "out_of_memory",
        "detected_at": "2026-01-02T03:04:05Z",
        "memory_limit_mib": 1
    });
    let mut record: SandboxInterruption = serde_json::from_value(original.clone()).unwrap();
    assert_eq!(record.validate(), Ok(()));
    assert_eq!(record.cause, SandboxInterruptionCause::OutOfMemory);
    assert_eq!(serde_json::to_value(&record).unwrap(), original);
    record.memory_limit_mib = 0;
    assert_eq!(
        record.validate(),
        Err(SandboxModelError::InvalidValue {
            field: "sandbox.interruption"
        })
    );
    record.memory_limit_mib = 1;
    record.detected_at = "invalid".into();
    assert_eq!(
        record.validate(),
        Err(SandboxModelError::InvalidValue {
            field: "sandbox.interruption"
        })
    );
}

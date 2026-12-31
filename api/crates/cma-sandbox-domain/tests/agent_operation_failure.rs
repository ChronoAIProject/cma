use cma_sandbox_domain::agent_operation::AgentOperationFailure;
use cma_sandbox_domain::SandboxModelError;
use serde_json::json;

#[test]
fn operation_failure_retains_exact_fields_and_refuses_invalid_values() {
    let at = "2026-01-02T03:04:05Z";
    let original = AgentOperationFailure::new(" code ", " detail ", at).unwrap();
    let wire = json!({"code": " code ", "detail": " detail ", "occurred_at": at});
    assert_eq!(serde_json::to_value(&original).unwrap(), wire);
    assert_eq!(
        serde_json::from_value::<AgentOperationFailure>(wire.clone()).unwrap(),
        original,
    );
    let mut extra = wire;
    extra["extra"] = json!(false);
    assert!(serde_json::from_value::<AgentOperationFailure>(extra).is_err());

    let maximum_code = "é".repeat(64);
    let maximum_detail = "é".repeat(2048);
    assert_eq!(
        AgentOperationFailure::new(&maximum_code, &maximum_detail, at),
        Ok(AgentOperationFailure {
            code: maximum_code,
            detail: maximum_detail,
            occurred_at: at.into(),
        }),
    );

    let refused = Err(SandboxModelError::invalid_value("agent.operation.failure"));
    for (code, detail, time) in [
        ("".into(), "valid".into(), at),
        (" 	".into(), "valid".into(), at),
        ("valid".into(), " ".into(), at),
        (format!("{}a", "é".repeat(64)), "valid".into(), at),
        ("valid".into(), format!("{}a", "é".repeat(2048)), at),
        ("valid".into(), "valid".into(), "2026-02-30T00:00:00Z"),
        ("valid".into(), "valid".into(), "2026-01-02T03:04:05+00:00"),
    ] {
        assert_eq!(AgentOperationFailure::new(code, detail, time), refused);
    }
}

use cma_sandbox_domain::binding::retained_authority::{
    BindingGenerationGuard, ConversationResetFormat,
};
use serde_json::{from_value, json, to_value};

#[test]
fn binding_generation_requires_an_exact_preparation_identity() {
    let digest = "0123456789abcdef".repeat(4);
    let key = format!("bprep_{digest}");
    let wire = json!({"generation": 0, "operation_id": key});
    let mut guard: BindingGenerationGuard = from_value(wire.clone()).unwrap();
    assert_eq!(to_value(&guard).unwrap(), wire);
    assert!(guard.valid(0));
    assert!(!guard.valid(1));
    guard.generation = u64::MAX;
    assert!(guard.valid(u64::MAX));
    assert!(!guard.valid(u64::MAX - 1));
    for operation_id in [
        format!("bprep_{}", &digest[..63]),
        format!("bprep_{digest}0"),
        format!("Bprep_{digest}"),
        format!("bprep_{}", digest.to_uppercase()),
        format!("bprep_{}g", &digest[..63]),
        format!("bprep_{}é", &digest[..62]),
    ] {
        guard.operation_id = operation_id;
        assert!(!guard.valid(u64::MAX));
    }
    let mut extra = wire;
    extra["other"] = json!(1);
    assert!(from_value::<BindingGenerationGuard>(extra).is_err());
    assert_eq!(to_value(ConversationResetFormat::V1).unwrap(), "v1");
    for unknown in [json!("v2"), json!(1), json!(null)] {
        assert!(from_value::<ConversationResetFormat>(unknown).is_err());
    }
}

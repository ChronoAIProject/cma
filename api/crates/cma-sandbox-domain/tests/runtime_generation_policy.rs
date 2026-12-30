use cma_sandbox_domain::runtime_generation_policy::{
    plan_runtime_generation, RuntimeGenerationPlan::*,
};

#[test]
fn generation_custody_precedes_new_allocation() {
    assert_eq!(
        plan_runtime_generation(Some(2), Some(8), u64::MAX, u64::MAX),
        Replay(2)
    );
    assert_eq!(
        plan_runtime_generation(None, Some(8), u64::MAX, 5),
        Reserve(8)
    );
    assert_eq!(plan_runtime_generation(None, Some(8), 1, 8), Reserve(8));
    assert_eq!(plan_runtime_generation(None, Some(8), 1, 9), Refuse);
    assert_eq!(plan_runtime_generation(None, None, 2, 10), Reserve(10));
    assert_eq!(plan_runtime_generation(None, None, 2, 1), Reserve(3));
    assert_eq!(
        plan_runtime_generation(None, None, u64::MAX - 1, 1),
        Reserve(u64::MAX)
    );
    assert_eq!(plan_runtime_generation(None, None, u64::MAX, 1), Refuse);
}

#[test]
fn generation_successor_retains_only_the_same_runtime_custody() {
    use cma_sandbox_domain::runtime_binding::{
        runtime_generation_successor_allowed as allows, RuntimeBinding,
    };
    let runtime = RuntimeBinding {
        runtime_id: "original-handle".into(),
        runtime_version: "original-image".into(),
        boot_id: Some("original-boot".into()),
        provision_generation: Some(3),
        bound_at: "recorded".into(),
    };
    let a = Some(&runtime);
    assert!(allows(a, a, 3, 3));
    assert!(!allows(a, a, 3, 2));
    assert!(allows(a, None, 3, 3));
    let mut successor = runtime.clone();
    successor.boot_id = None;
    assert!(!allows(a, Some(&successor), 3, 3));
    successor.boot_id = runtime.boot_id.clone();
    successor.provision_generation = Some(4);
    assert!(!allows(a, Some(&successor), 3, 4));
    successor.runtime_id = "next-handle".into();
    assert!(allows(a, Some(&successor), 3, 4));
    successor.provision_generation = Some(2);
    assert!(!allows(a, Some(&successor), 3, 4));
    successor.provision_generation = None;
    assert!(!allows(a, Some(&successor), 3, 4));
    assert!(allows(None, Some(&successor), 0, 4));
}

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

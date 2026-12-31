use cma_sandbox_domain::retained_runtime_migration::{
    runtime_image_origin_preserved, SandboxRuntimeImageOrigin,
};

#[test]
fn ordinary_save_keeps_exact_image_origin() {
    let retained = [
        (None, "null"),
        (
            Some(SandboxRuntimeImageOrigin::ManagedDesktop),
            "\"managed_desktop\"",
        ),
        (
            Some(SandboxRuntimeImageOrigin::ManagedMachine),
            "\"managed_machine\"",
        ),
        (
            Some(SandboxRuntimeImageOrigin::UserSelected),
            "\"user_selected\"",
        ),
    ];
    for (current, wire) in retained {
        assert_eq!(serde_json::to_string(&current).unwrap(), wire);
        assert_eq!(
            serde_json::from_str::<Option<SandboxRuntimeImageOrigin>>(wire).unwrap(),
            current
        );
        for (next, next_wire) in retained {
            assert_eq!(
                runtime_image_origin_preserved(current, next),
                wire == next_wire
            );
        }
    }
}

use cma_sandbox_adapter::sandbox_owner_policy::{
    sandbox_owner_identity_matches, sandbox_owner_scope_matches, SandboxOwnerIdentity,
};

#[test]
fn sandbox_owner_matches_every_runtime_coordinate() {
    let original = SandboxOwnerIdentity {
        handle: "runtime",
        sandbox: "sandbox",
        generation: 4,
        home: "home",
        boot: "boot",
    };
    assert!(sandbox_owner_identity_matches(original, original));
    for observed in [
        SandboxOwnerIdentity { handle: "other", ..original },
        SandboxOwnerIdentity { sandbox: "other", ..original },
        SandboxOwnerIdentity { generation: 3, ..original },
        SandboxOwnerIdentity { home: "other", ..original },
        SandboxOwnerIdentity { boot: "other", ..original },
    ] {
        assert!(!sandbox_owner_identity_matches(original, observed));
    }
    assert!(sandbox_owner_scope_matches("runtime", Some("runtime")));
    assert!(!sandbox_owner_scope_matches("runtime", Some("runtime-new")));
    assert!(!sandbox_owner_scope_matches("runtime", None));
}

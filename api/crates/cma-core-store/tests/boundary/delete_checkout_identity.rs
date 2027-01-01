use cma_core_store::delete_publication::checkout::{same_checkout_identity, CheckoutIdentity};

#[test]
fn offline_checkout_identity_requires_every_coordinate() {
    let saved = CheckoutIdentity {
        worktree: "wt-1",
        workspace: "workspace",
        sandbox: "sandbox",
        owner: "owner",
        name: "wt-1",
        path: "/workspace/.worktrees/wt-1",
        agent: Some("agent"),
    };
    assert!(same_checkout_identity(saved, saved));
    for changed in [
        CheckoutIdentity {
            worktree: "wt-2",
            ..saved
        },
        CheckoutIdentity {
            workspace: "another",
            ..saved
        },
        CheckoutIdentity {
            sandbox: "another",
            ..saved
        },
        CheckoutIdentity {
            owner: "other",
            ..saved
        },
        CheckoutIdentity {
            name: "wt-2",
            ..saved
        },
        CheckoutIdentity {
            path: "/workspace/.worktrees/wt-2",
            ..saved
        },
        CheckoutIdentity {
            agent: Some("other"),
            ..saved
        },
        CheckoutIdentity {
            agent: None,
            ..saved
        },
    ] {
        assert!(!same_checkout_identity(saved, changed));
        assert!(!same_checkout_identity(changed, saved));
    }
    let unbound = CheckoutIdentity {
        agent: None,
        ..saved
    };
    assert!(same_checkout_identity(unbound, unbound));
}

use cma_core_store::delete_publication::checkout::{same_checkout_identity, CheckoutIdentity};
use vstd::prelude::*;

verus! {
    fn removed_checkout_keeps_every_identity(saved: CheckoutIdentity<'_>, current: CheckoutIdentity<'_>) {
        let matches = same_checkout_identity(saved, current);
        let original = CheckoutIdentity {
            worktree: "wt-1", workspace: "workspace", sandbox: "sandbox", owner: "owner",
            name: "wt-1", path: "/workspace/.worktrees/wt-1", agent: Some("agent"),
        };
        let different = CheckoutIdentity {
            worktree: "wt-1", workspace: "workspace", sandbox: "sandbox", owner: "other",
            name: "wt-1", path: "/workspace/.worktrees/wt-1", agent: Some("agent"),
        };
        let unbound = CheckoutIdentity {
            worktree: "wt-1", workspace: "workspace", sandbox: "sandbox", owner: "owner",
            name: "wt-1", path: "/workspace/.worktrees/wt-1", agent: None,
        };
        let exact = same_checkout_identity(original, original);
        let foreign = same_checkout_identity(original, different);
        let missing = same_checkout_identity(original, unbound);
        let both_absent = same_checkout_identity(unbound, unbound);
        assert((matches ==> saved.owner@ == current.owner@ && saved.path@ == current.path@) && exact && !foreign && !missing && both_absent); // checks offline_checkout_identity_rule with delete_checkout_identity_client::removed_checkout_keeps_every_identity in delete_checkout_identity::offline_checkout_identity_requires_every_coordinate
    }
}

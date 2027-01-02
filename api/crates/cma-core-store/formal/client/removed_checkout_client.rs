use cma_core_store::delete_publication::{checkout::CheckoutIdentity, removed_checkout::*};
use cma_sandbox_domain::status::WorktreeStatus;
use vstd::prelude::*;

verus! {
    fn removed() {
        proof { reveal_strlit(""); reveal_strlit("commit"); reveal_strlit("cma/wt-1"); reveal_strlit("cma/wt-1-key"); reveal_strlit("conversation"); reveal_strlit("agent"); reveal_strlit("other"); }
        let identity = CheckoutIdentity {
            worktree: "tree", workspace: "workspace", sandbox: "sandbox", owner: "owner",
            name: "wt-1", path: "/workspace/.worktrees/wt-1", agent: Some("agent"),
        };
        let unbound = CheckoutIdentity { agent: None, ..identity };
        let now = RemovedCheckout {
            agent: "agent", created_at: "created", operation: "operation", key: "key",
            original_branch: "cma/wt-1", opened_branch: "cma/wt-1-key", branch: "cma/wt-1-key",
            base_commit: "commit", identity,
        };
        let receipt = StartupReceipt {
            operation: "operation", fence: Some(3), provenance_fence: 3,
            created_at: Some("created"), request: Some("request"), kept_open: None,
        };
        let process = OpenedProcess {
            agent: "agent", key: "key", path: "/workspace/.worktrees/wt-1", branch: "cma/wt-1-key",
            base_commit: "commit", request: "request", conversation: "conversation", generation: 7,
        };
        let entry = OpeningEntry { agent: "agent", opened: Some(("conversation", 7)) };
        let creating = CheckoutStage { status: WorktreeStatus::Creating, branch: "cma/wt-1", base_commit: "", identity };
        let ready = CheckoutStage { status: WorktreeStatus::Ready, branch: "cma/wt-1-key", base_commit: "commit", identity };
        let proved = removed_checkout_opened(&now, &receipt, &process, &entry, &creating, &ready);
        let swapped = removed_checkout_opened(&now, &receipt, &process, &entry, &ready, &creating);
        let fenced = removed_checkout_opened(&now, &StartupReceipt { fence: Some(4), ..receipt }, &process, &entry, &creating, &ready);
        let reopened = removed_checkout_opened(&now, &StartupReceipt { kept_open: Some(false), ..receipt }, &process, &entry, &creating, &ready);
        let foreign = removed_checkout_opened(&now, &receipt, &OpenedProcess { agent: "other", ..process }, &entry, &creating, &ready);
        let another = removed_checkout_opened(&now, &receipt, &process, &OpeningEntry { opened: Some(("other", 7)), ..entry }, &creating, &ready);
        let first = removed_checkout_opened(&now, &receipt, &process, &entry, &CheckoutStage { identity: unbound, ..creating }, &ready);
        let last = removed_checkout_opened(&now, &receipt, &process, &entry, &creating, &CheckoutStage { identity: unbound, ..ready });
        assert(proved && !swapped && !fenced && !reopened && !foreign && !another && !first && !last); // checks removed_checkout_opened_rule with removed_checkout_client::removed in removed_checkout::a_removed_checkout_needs_every_part_of_its_own_startup
    }

    fn provenance() {
        proof {
            reveal_strlit(""); reveal_strlit("boot"); reveal_strlit("sandbox");
            reveal_strlit("workspace"); reveal_strlit("home"); reveal_strlit("other");
        }
        let observed = RemovedCheckoutProvenance {
            origin_fence: 1, sandbox: "sandbox", generation: 2, boot: "boot", home: "home", workspace: Some("workspace"),
        };
        let exact = removed_checkout_provenance_matches(observed, "sandbox", "workspace", "home");
        let new_fence = removed_checkout_provenance_matches(RemovedCheckoutProvenance { origin_fence: 2, ..observed }, "sandbox", "workspace", "home");
        let no_boot = removed_checkout_provenance_matches(RemovedCheckoutProvenance { boot: "", ..observed }, "sandbox", "workspace", "home");
        let no_generation = removed_checkout_provenance_matches(RemovedCheckoutProvenance { generation: 0, ..observed }, "sandbox", "workspace", "home");
        let wrong_sandbox = removed_checkout_provenance_matches(observed, "other", "workspace", "home");
        let wrong_workspace = removed_checkout_provenance_matches(observed, "sandbox", "other", "home");
        let wrong_home = removed_checkout_provenance_matches(observed, "sandbox", "workspace", "other");
        assert(exact && !new_fence && !no_boot && !no_generation && !wrong_sandbox && !wrong_workspace && !wrong_home); // checks removed_checkout_provenance_result with removed_checkout_client::provenance in removed_checkout::offline_checkout_preserves_the_first_startup_home_and_scope
    }
}

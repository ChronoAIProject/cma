use cma_core_store::delete_publication::{
    checkout::{CheckoutIdentity, offline_checkout_identity_rule},
    removed_checkout::*,
};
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
        let unbound_creating = CheckoutStage { identity: unbound, ..creating };
        let unbound_ready = CheckoutStage { identity: unbound, ..ready };
        proof {
            assert(exists |same: bool| #[trigger] offline_checkout_identity_rule(identity, identity, same) && same) by {
                assert(offline_checkout_identity_rule(identity, identity, true));
            };
            assert forall |same: bool| #[trigger] offline_checkout_identity_rule(unbound, identity, same) implies !same by {
                assert(unbound.agent is None && identity.agent is Some);
            };
            assert(removed_checkout_stage(&now, &creating, now.original_branch));
            assert(removed_checkout_stage(&now, &ready, now.opened_branch));
            assert(!removed_checkout_stage(&now, &unbound_creating, now.original_branch));
            assert(!removed_checkout_stage(&now, &unbound_ready, now.opened_branch));
        }
        let proved = removed_checkout_opened(&now, &receipt, &process, &entry, &creating, &ready);
        let swapped = removed_checkout_opened(&now, &receipt, &process, &entry, &ready, &creating);
        let fenced = removed_checkout_opened(&now, &StartupReceipt { fence: Some(4), ..receipt }, &process, &entry, &creating, &ready);
        let reopened = removed_checkout_opened(&now, &StartupReceipt { kept_open: Some(false), ..receipt }, &process, &entry, &creating, &ready);
        let foreign = removed_checkout_opened(&now, &receipt, &OpenedProcess { agent: "other", ..process }, &entry, &creating, &ready);
        let another = removed_checkout_opened(&now, &receipt, &process, &OpeningEntry { opened: Some(("other", 7)), ..entry }, &creating, &ready);
        let first = removed_checkout_opened(&now, &receipt, &process, &entry, &unbound_creating, &ready);
        let last = removed_checkout_opened(&now, &receipt, &process, &entry, &creating, &unbound_ready);
        assert(!fenced && !reopened && !foreign);
        assert(proved && !swapped && !another && !first && !last); // checks removed_checkout_opened_rule with removed_checkout_client::removed in removed_checkout::a_removed_checkout_needs_every_part_of_its_own_startup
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

    fn retained_identity() {
        let key = [b'a'; 64];
        let invalid_key = [b'x'; 64];
        proof {
            reveal_strlit(""); reveal_strlit("commit"); reveal_strlit("path"); reveal_strlit("moved");
            reveal_strlit("cma/wt-1");
            assert forall |i: int| 0 <= i < 64 implies #[trigger] key@[i] == b'a' by {};
            assert(invalid_key@[0] == b'x');
        }
        let retained = RemovedCheckoutIdentity {
            slot_number: Some(1), path: "path", expected_path: "path", branch: "cma/wt-1",
            original_branch: "cma/wt-1", key: Some((&key, "key")), runtime_attachment: false,
            base_commit: "commit", workspace_commit: Some("commit"),
        };
        let invalid = removed_checkout_identity(RemovedCheckoutIdentity { path: "moved", ..retained });
        let zero_slot = removed_checkout_identity(RemovedCheckoutIdentity { slot_number: Some(0), ..retained });
        let missing_slot = removed_checkout_identity(RemovedCheckoutIdentity { slot_number: None, ..retained });
        let keyless = removed_checkout_identity(RemovedCheckoutIdentity { key: None, ..retained });
        let attached = removed_checkout_identity(RemovedCheckoutIdentity { key: None, runtime_attachment: true, ..retained });
        let wrong_branch = removed_checkout_identity(RemovedCheckoutIdentity { key: None, branch: "moved", ..retained });
        let bad_hex = removed_checkout_identity(RemovedCheckoutIdentity { key: Some((&invalid_key, "key")), ..retained });
        let no_commit = removed_checkout_identity(RemovedCheckoutIdentity { base_commit: "", workspace_commit: Some(""), ..retained });
        let wrong_commit = removed_checkout_identity(RemovedCheckoutIdentity { workspace_commit: Some("moved"), ..retained });
        let retained = removed_checkout_identity(retained);
        assert(zero_slot is Refuse && missing_slot is Refuse && wrong_branch is Refuse && bad_hex is Refuse && no_commit is Refuse && wrong_commit is Refuse);
        assert(invalid is Refuse && keyless is VerifyNoOpen && attached is Refuse && (retained matches RemovedCheckoutIdentityAction::ReadStartup(key) && key@ == "key"@)); // checks removed_checkout_identity_result with removed_checkout_client::retained_identity in removed_checkout::removed_checkout_identity_distinguishes_keyless_and_materialized_paths
    }

    fn startup_source() {
        proof { reveal_strlit(""); reveal_strlit("startup"); reveal_strlit("key"); reveal_strlit("changed"); }
        let ready = removed_checkout_startup_read("startup", "key", "key", true);
        let pending = removed_checkout_startup_read("startup", "key", "key", false);
        let wrong = removed_checkout_startup_read("startup", "key", "changed", true);
        let missing = removed_checkout_startup_read("", "key", "key", true);
        assert(ready is ReadyReceipt && pending is PendingOpen && wrong is Refuse && missing is Refuse); // checks removed_checkout_startup_read_result with removed_checkout_client::startup_source in removed_checkout::removed_checkout_reads_ready_before_pending_under_the_original_key
    }

    fn pending_checkout() {
        proof {
            reveal_strlit("key"); reveal_strlit("original"); reveal_strlit("opened"); reveal_strlit("changed");
            reveal_strlit("agent"); reveal_strlit("workspace"); reveal_strlit("worktree"); reveal_strlit("commit");
        }
        let target = PendingCheckoutIdentity {
            effect: "key", agent: "agent", workspace: "workspace", worktree: "worktree", commit: "commit",
        };
        let observed = pending_removed_checkout(target, target, "original", "original", "opened", None);
        let stored = pending_removed_checkout(target, target, "opened", "original", "opened", Some(("key", "digest")));
        let wrong_effect = pending_removed_checkout(target, target, "opened", "original", "opened", Some(("changed", "digest")));
        let wrong_branch = pending_removed_checkout(target, target, "changed", "original", "opened", None);
        let wrong_payload_effect = pending_removed_checkout(PendingCheckoutIdentity { effect: "changed", ..target }, target, "opened", "original", "opened", None);
        let wrong_agent = pending_removed_checkout(PendingCheckoutIdentity { agent: "changed", ..target }, target, "opened", "original", "opened", None);
        let wrong_workspace = pending_removed_checkout(PendingCheckoutIdentity { workspace: "changed", ..target }, target, "opened", "original", "opened", None);
        let wrong_worktree = pending_removed_checkout(PendingCheckoutIdentity { worktree: "changed", ..target }, target, "opened", "original", "opened", None);
        let wrong_commit = pending_removed_checkout(PendingCheckoutIdentity { commit: "changed", ..target }, target, "opened", "original", "opened", None);
        assert(wrong_payload_effect is Refuse && wrong_agent is Refuse && wrong_workspace is Refuse && wrong_worktree is Refuse && wrong_commit is Refuse);
        assert(observed is ReadProvenance && wrong_effect is Refuse && wrong_branch is Refuse && (stored matches PendingCheckoutAction::VerifyStoredDigest(digest) && digest@ == "digest"@)); // checks pending_removed_checkout_result with removed_checkout_client::pending_checkout in removed_checkout::pending_checkout_keeps_its_open_identity_and_original_digest
    }
}

use cma_operation_runner::original_open::*;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorktreeStatus},
};

fn workspace() -> OfflineWorkspace<'static> {
    OfflineWorkspace {
        id: "workspace",
        sandbox: "sandbox",
        owner: "owner",
        created_at: "created",
        name: "name",
        path: "/workspace",
        commit: Some("base"),
    }
}

fn checkout() -> OfflineTree<'static> {
    OfflineTree {
        id: "tree",
        agent: Some("agent"),
        workspace: "workspace",
        sandbox: "sandbox",
        owner: "owner",
        name: "wt-3",
        path: "/workspace/.worktrees/wt-3",
        base: "base",
        status: WorktreeStatus::Creating,
        branch: "cma/wt-3",
    }
}

fn original_lease() -> StartupLease<'static> {
    StartupLease {
        id: "operation",
        kind: MajorOpKind::StartAgent,
        fence: 1,
        origin: 1,
        owner: "unclaimed",
        phase: OpExecPhase::Executing,
    }
}

fn proof_row() -> OpenProof<'static> {
    OpenProof {
        key: "key",
        digest: "digest",
        agent: "agent",
        fence: 1,
        path: "/workspace/.worktrees/wt-3",
        branch: "cma/wt-3-key",
        base: "base",
    }
}

#[test]
fn scope_keeps_all_locked_links_and_the_current_workspace_identity() {
    let workspace = workspace();
    let tree = checkout();
    let sandbox = OfflineParent {
        id: "sandbox",
        owner: "owner",
        status: SandboxStatus::Paused,
        runtime: false,
    };
    let agent = OfflineAgent {
        id: "agent",
        workspace: "workspace",
        sandbox: "sandbox",
        owner: "owner",
        tree: "tree",
    };
    let ok = offline_open_scope(sandbox, workspace, workspace, agent, tree, true, true, true);
    let replaced = OfflineWorkspace {
        created_at: "replaced",
        ..workspace
    };
    let newer = offline_open_scope(sandbox, replaced, workspace, agent, tree, true, true, true);
    let other = OfflineTree {
        agent: Some("another"),
        ..tree
    };
    let wrong_link = offline_open_scope(
        sandbox, workspace, workspace, agent, other, true, true, true,
    );
    let live = offline_open_scope(
        OfflineParent {
            runtime: true,
            ..sandbox
        },
        workspace,
        workspace,
        agent,
        tree,
        true,
        true,
        true,
    );
    let path = offline_open_scope(
        sandbox, workspace, workspace, agent, tree, true, true, false,
    );
    let stale = offline_open_scope(
        sandbox, workspace, workspace, agent, tree, false, true, true,
    );
    assert!(ok && !newer && !wrong_link && !live && !path && !stale);
}

#[test]
fn optional_open_text_preserves_absence_and_value() {
    let absent = offline_optional_text(None, None);
    let exact = offline_optional_text(Some("base"), Some("base"));
    let missing = offline_optional_text(Some("base"), None);
    let changed = offline_optional_text(Some("base"), Some("other"));
    assert!(absent && exact && !missing && !changed);
}

#[test]
fn published_startup_lease_wins_and_preserves_origin_bounds() {
    let current = original_lease();
    let published = StartupLease {
        id: "published",
        fence: 5,
        origin: 2,
        ..current
    };
    let exact = offline_startup_lease(Some(published), Some(current));
    let chosen = offline_startup_lease(None, Some(current));
    let late_origin = offline_startup_lease(
        Some(StartupLease {
            origin: 6,
            ..published
        }),
        Some(current),
    );
    let wrong_kind = offline_startup_lease(
        None,
        Some(StartupLease {
            kind: MajorOpKind::StopAgent,
            ..current
        }),
    );
    let absent = offline_startup_lease(None, None);
    let ordered = exact.unwrap().unwrap().id == published.id
        && chosen.unwrap().unwrap().id == current.id
        && late_origin.is_err()
        && wrong_kind.is_err()
        && matches!(absent, Ok(None));
    assert!(ordered);
}

#[test]
fn only_the_original_unclaimed_startup_still_reserves_a_checkout() {
    let first = original_lease();
    let unclaimed = offline_startup_unclaimed(first, "unclaimed");
    let claimed = offline_startup_unclaimed(
        StartupLease {
            owner: "worker",
            ..first
        },
        "unclaimed",
    );
    let advanced = offline_startup_unclaimed(StartupLease { fence: 2, ..first }, "unclaimed");
    let rollback = offline_startup_unclaimed(
        StartupLease {
            phase: OpExecPhase::FencingRollback,
            ..first
        },
        "unclaimed",
    );
    assert!(unclaimed && !claimed && !advanced && !rollback);
}

#[test]
fn pristine_removed_checkout_checks_all_journal_obligations() {
    let journal = OfflineStartupJournal {
        receiver: false,
        first_release: false,
        first_interruption: false,
    };
    let bare = OfflineStartup {
        pin: false,
        publication: false,
        journal,
        lease_unclaimed: Some(true),
    };
    let missing = offline_open_pristine(
        WorktreeStatus::Removed,
        true,
        true,
        "cma/wt-3",
        "cma/wt-3",
        None,
    );
    let pristine = offline_open_pristine(
        WorktreeStatus::Removed,
        true,
        true,
        "cma/wt-3",
        "cma/wt-3",
        Some(bare),
    );
    let pinned = offline_open_pristine(
        WorktreeStatus::Removed,
        true,
        true,
        "cma/wt-3",
        "cma/wt-3",
        Some(OfflineStartup { pin: true, ..bare }),
    );
    let interrupted = offline_open_pristine(
        WorktreeStatus::Removed,
        true,
        true,
        "cma/wt-3",
        "cma/wt-3",
        Some(OfflineStartup {
            journal: OfflineStartupJournal {
                first_interruption: true,
                ..journal
            },
            ..bare
        }),
    );
    let claimed = offline_open_pristine(
        WorktreeStatus::Removed,
        true,
        true,
        "cma/wt-3",
        "cma/wt-3",
        Some(OfflineStartup {
            lease_unclaimed: Some(false),
            ..bare
        }),
    );
    let live = offline_open_pristine(
        WorktreeStatus::Creating,
        true,
        true,
        "cma/wt-3",
        "cma/wt-3",
        None,
    );
    let wrong_branch = offline_open_pristine(
        WorktreeStatus::Removed,
        true,
        true,
        "cma/old",
        "cma/wt-3",
        None,
    );
    assert!(missing && pristine && !pinned && !interrupted && !claimed && !live && !wrong_branch);
}

#[test]
fn dispatch_absence_checks_the_last_conversation_coordinate() {
    let clean = OfflineDispatch {
        original_open: false,
        work_lease: false,
        work_receipts: false,
        cleanup_debt: false,
        cleanup_hold: false,
        restart_order: false,
        skills: false,
        warm_conversation: false,
        live_skills: false,
        recovered_trees: false,
        ready: false,
        conversation: false,
        generation: false,
        active_turn: false,
        operation: false,
        queued: false,
    };
    let absent = offline_no_dispatch(clean);
    let queued = offline_no_dispatch(OfflineDispatch {
        queued: true,
        ..clean
    });
    let recovered = offline_no_dispatch(OfflineDispatch {
        recovered_trees: true,
        ..clean
    });
    let receipt = offline_no_dispatch(OfflineDispatch {
        original_open: true,
        ..clean
    });
    assert!(absent && !queued && !recovered && !receipt);
}

#[test]
fn pinned_open_preserves_the_original_branch_authority_and_proof() {
    let pin = OpenPin {
        operation: "operation",
        origin: 1,
        key: "key",
        digest: "digest",
        sandbox: "sandbox",
        home: "home",
        workspace: Some("workspace"),
        tree: "tree",
        path: "/workspace/.worktrees/wt-3",
        branch: "cma/wt-3",
        agent: "agent",
        target_workspace: "name",
        target_tree: "wt-3",
        base: "base",
    };
    let workspace = workspace();
    let tree = checkout();
    let expected = OpenKey {
        effect: "key",
        unmaterialized: "cma/wt-3",
        materialized: "cma/wt-3-key",
    };
    let prior = proof_row();
    let lease = original_lease();
    let bare = offline_open_pin(
        pin,
        "home",
        workspace,
        tree,
        expected,
        Some(lease),
        Some(prior),
    );
    let ready = OfflineTree {
        status: WorktreeStatus::Ready,
        branch: "cma/wt-3-key",
        ..tree
    };
    let opened = offline_open_pin(pin, "home", workspace, ready, expected, None, None);
    let ready_bare = offline_open_pin(
        pin,
        "home",
        workspace,
        OfflineTree {
            status: WorktreeStatus::Ready,
            ..tree
        },
        expected,
        None,
        None,
    );
    let removed = offline_open_pin(
        pin,
        "home",
        workspace,
        OfflineTree {
            status: WorktreeStatus::Removed,
            ..tree
        },
        expected,
        None,
        None,
    );
    let failed = offline_open_pin(
        pin,
        "home",
        workspace,
        OfflineTree {
            status: WorktreeStatus::Failed,
            ..ready
        },
        expected,
        None,
        None,
    );
    let home = offline_open_pin(pin, "other", workspace, tree, expected, None, None);
    let drift = offline_open_pin(
        pin,
        "home",
        workspace,
        tree,
        expected,
        None,
        Some(OpenProof {
            digest: "foreign",
            ..prior
        }),
    );
    let substituted = offline_open_pin(
        pin,
        "home",
        workspace,
        tree,
        expected,
        Some(StartupLease {
            id: "other",
            ..lease
        }),
        None,
    );
    let exact = bare == Some("key")
        && opened == Some("key")
        && removed == Some("key")
        && ready_bare.is_none()
        && failed.is_none()
        && home.is_none()
        && drift.is_none()
        && substituted.is_none();
    assert!(exact);
}

#[test]
fn pinned_receipt_reads_the_conversation_only_for_both_exact_values() {
    let exact =
        offline_open_receipt_conversation("key", "digest", "key", "digest", Some("session"));
    let digest =
        offline_open_receipt_conversation("key", "digest", "key", "foreign", Some("session"));
    let key =
        offline_open_receipt_conversation("key", "digest", "foreign", "digest", Some("session"));
    let absent = offline_open_receipt_conversation("key", "digest", "key", "digest", None);
    assert!(exact == Some("session") && digest.is_none() && key.is_none() && absent.is_none());
}

#[test]
fn rejected_pin_precedes_publication_and_removed_pin_loses_no_key() {
    let invalid = offline_open_route(Err(()), true, WorktreeStatus::Removed);
    let published = offline_open_route(Ok(Some("key")), true, WorktreeStatus::Removed);
    let pending = offline_open_route(Ok(Some("key")), false, WorktreeStatus::Creating);
    let removed = offline_open_route(Ok(Some("key")), false, WorktreeStatus::Removed);
    let startup = offline_open_route(Ok(None), false, WorktreeStatus::Creating);
    let exact = matches!(invalid, OfflineOpenRoute::Conflict)
        && matches!(published, OfflineOpenRoute::ReadPublication)
        && matches!(startup, OfflineOpenRoute::CheckReservation)
        && pending == OfflineOpenRoute::Pinned(Some("key"))
        && removed == OfflineOpenRoute::Pinned(None);
    assert!(exact);
}

#[test]
fn publication_needs_its_home_commit_and_no_current_lease() {
    let workspace = workspace();
    let reserved = checkout();
    let ready = OfflineTree {
        status: WorktreeStatus::Ready,
        ..reserved
    };
    let accepted = offline_published_entry(false, "home", "home", workspace, ready, ready);
    let live = offline_published_entry(true, "home", "home", workspace, ready, ready);
    let moved = offline_published_entry(false, "old", "home", workspace, ready, ready);
    let stale = offline_published_entry(
        false,
        "home",
        "home",
        workspace,
        ready,
        OfflineTree { base: "", ..ready },
    );
    let unready = offline_published_entry(false, "home", "home", workspace, reserved, ready);
    let changed = offline_published_entry(
        false,
        "home",
        "home",
        OfflineWorkspace {
            commit: None,
            ..workspace
        },
        ready,
        ready,
    );
    assert!(accepted && !live && !moved && !stale && !unready && !changed);
}

#[test]
fn checkout_identity_keeps_every_field_except_status_and_branch() {
    let original = checkout();
    let ready = OfflineTree {
        status: WorktreeStatus::Ready,
        branch: "other",
        ..original
    };
    let same = offline_same_checkout(original, ready);
    let owner = offline_same_checkout(
        original,
        OfflineTree {
            owner: "other",
            ..ready
        },
    );
    let child = offline_same_checkout(
        original,
        OfflineTree {
            agent: None,
            ..ready
        },
    );
    let base = offline_same_checkout(
        original,
        OfflineTree {
            base: "other",
            ..ready
        },
    );
    assert!(same && !owner && !child && !base);
}

#[test]
fn published_checkout_returns_only_its_exact_original_receipt_key() {
    let source = checkout();
    let ready = OfflineTree {
        status: WorktreeStatus::Ready,
        branch: "cma/wt-3-key",
        ..source
    };
    let proof = proof_row();
    let state = PublishedCheckout {
        source,
        ready,
        current: ready,
        proof,
        expected: OpenKey {
            effect: "key",
            unmaterialized: "cma/wt-3",
            materialized: "cma/wt-3-key",
        },
        agent: "agent",
        fence: 1,
        receipt: PublishedOpenReceipt::Exact,
    };
    let exact = offline_published_checkout(state);
    let removed = offline_published_checkout(PublishedCheckout {
        current: OfflineTree {
            status: WorktreeStatus::Removed,
            ..ready
        },
        ..state
    });
    let wrong = offline_published_checkout(PublishedCheckout {
        proof: OpenProof { fence: 2, ..proof },
        ..state
    });
    let missing = offline_published_checkout(PublishedCheckout {
        receipt: PublishedOpenReceipt::ConstructionRefused,
        ..state
    });
    let no_stored = offline_published_checkout(PublishedCheckout {
        receipt: PublishedOpenReceipt::StoredAbsent,
        ..state
    });
    let drift = offline_published_checkout(PublishedCheckout {
        receipt: PublishedOpenReceipt::Mismatch,
        ..state
    });
    let replaced = offline_published_checkout(PublishedCheckout {
        source: OfflineTree {
            path: "/another",
            ..source
        },
        ..state
    });
    assert!(
        exact == Ok(Some("key"))
            && removed == Ok(None)
            && wrong.is_err()
            && missing.is_err()
            && no_stored == Ok(Some("key"))
            && drift.is_err()
            && replaced.is_err()
    );
}

#[test]
fn reserved_checkout_requires_the_original_unclaimed_and_empty_journal() {
    let workspace = workspace();
    let tree = checkout();
    let journal = OfflineStartupJournal {
        receiver: false,
        first_release: false,
        first_interruption: false,
    };
    let exact = offline_open_reserved(workspace, tree, "cma/wt-3", journal, true, true);
    let empty_base = offline_open_reserved(
        workspace,
        OfflineTree { base: "", ..tree },
        "cma/wt-3",
        journal,
        true,
        true,
    );
    let held = offline_open_reserved(workspace, tree, "cma/wt-3", journal, false, true);
    let dispatched = offline_open_reserved(workspace, tree, "cma/wt-3", journal, true, false);
    let release = offline_open_reserved(
        workspace,
        tree,
        "cma/wt-3",
        OfflineStartupJournal {
            first_release: true,
            ..journal
        },
        true,
        true,
    );
    assert!(exact && empty_base && !held && !dispatched && !release);
}

#[test]
fn original_receipt_requires_the_authority_floor_and_runtime_generation() {
    let floor = original_open_receipt_start(3, 3, 1);
    let advanced = original_open_receipt_start(4, 3, 1);
    let old = original_open_receipt_start(2, 3, 1);
    let no_runtime = original_open_receipt_start(3, 3, 0);
    assert!(floor && advanced && !old && !no_runtime);
}

#[test]
fn original_receipt_keeps_the_numbered_and_historical_identities() {
    let original = NumberedOpenReceipt {
        origin: 1,
        admitted_operation_nonblank: true,
        conversation_nonblank: true,
        conversation: "conv",
        expected_effect: "effect",
    };
    let numbered = OriginalOpenIdentity::Numbered(original);
    let exact = original_open_receipt_identity("effect", "conv", numbered);
    let changed = original_open_receipt_identity("effect", "other", numbered);
    let wrong = original_open_receipt_identity("other", "conv", numbered);
    let missing = original_open_receipt_identity(
        "effect",
        "conv",
        OriginalOpenIdentity::Numbered(NumberedOpenReceipt {
            origin: 0,
            ..original
        }),
    );
    let legacy =
        original_open_receipt_identity("old", "other", OriginalOpenIdentity::Legacy("old"));
    let disguised = original_open_receipt_identity("old", "conv", numbered);
    assert!(exact && !changed && !wrong && !missing && legacy && !disguised);
}

#[test]
fn pin_receipt_refuses_before_publication() {
    let captured = 7;
    let stored = || StoredOpenReceipt {
        record: &captured,
        key: "key",
        digest: "digest",
    };
    let validate = |record: &u64, conversation: &str| *record == 7 && conversation == "session";
    let unreachable = |_: &u64, _: &str| panic!("identity must not be read");
    assert_eq!(
        offline_pinned_receipt("key", "digest", Some(stored()), Some("session"), validate),
        Ok(())
    );
    assert_eq!(
        offline_pinned_receipt("key", "digest", Some(stored()), Some("other"), validate),
        Err(())
    );
    assert_eq!(
        offline_pinned_receipt(
            "key",
            "foreign",
            Some(stored()),
            Some("session"),
            unreachable
        ),
        Err(())
    );
    assert_eq!(
        offline_pinned_receipt("key", "digest", Some(stored()), None, unreachable),
        Err(())
    );
    assert_eq!(
        offline_pinned_receipt("key", "digest", None, Some("session"), unreachable),
        Ok(())
    );
}

#[test]
fn publication_compares_the_whole_optional_receipts() {
    let record = (1, 7);
    let changed = (1, 9);
    let same = |stored: &(u64, u64), constructed: &(u64, u64)| stored == constructed;
    let unreachable = |_: &(u64, u64), _: &(u64, u64)| panic!("receipt is absent");
    assert_eq!(
        compare_published_open_receipt(Some(&record), Some(&record), same),
        PublishedOpenReceipt::Exact
    );
    assert_eq!(
        compare_published_open_receipt(Some(&record), Some(&changed), same),
        PublishedOpenReceipt::Mismatch
    );
    assert_eq!(
        compare_published_open_receipt(Some(&record), None, unreachable),
        PublishedOpenReceipt::StoredAbsent
    );
    assert_eq!(
        compare_published_open_receipt(None, Some(&record), unreachable),
        PublishedOpenReceipt::ConstructionRefused
    );
    assert_eq!(
        compare_published_open_receipt(None, None, unreachable),
        PublishedOpenReceipt::ConstructionRefused
    );
}

#[test]
fn receipt_metadata_precedes_effect_identity() {
    let digest = "a".repeat(64);
    let time = "1970-01-01T00:00:00Z";
    assert!(original_open_receipt_validation(&digest, time, || {
        original_open_receipt_identity("effect", "session", OriginalOpenIdentity::Legacy("effect"))
    }));
    assert!(!original_open_receipt_validation(&digest, time, || {
        original_open_receipt_identity("other", "session", OriginalOpenIdentity::Legacy("effect"))
    }));
    let unreachable = || panic!("malformed metadata must refuse before identity");
    assert!(!original_open_receipt_validation(
        &"A".repeat(64),
        time,
        unreachable
    ));
    assert!(!original_open_receipt_validation(
        &digest,
        "2026-02-30T00:00:00Z",
        unreachable
    ));
}

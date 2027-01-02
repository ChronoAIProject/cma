use cma_core_store::delete_publication::{
    checkout::CheckoutIdentity,
    removed_checkout::{
        removed_checkout_opened, removed_checkout_provenance_matches, CheckoutStage, OpenedProcess,
        OpeningEntry, RemovedCheckout, RemovedCheckoutProvenance, StartupReceipt,
    },
};
use cma_sandbox_domain::status::WorktreeStatus;

const IDENTITY: CheckoutIdentity<'static> = CheckoutIdentity {
    worktree: "tree",
    workspace: "workspace",
    sandbox: "sandbox",
    owner: "owner",
    name: "wt-1",
    path: "/work/.worktrees/wt-1",
    agent: Some("agent"),
};

#[test]
fn offline_checkout_preserves_the_first_startup_home_and_scope() {
    let observed = RemovedCheckoutProvenance {
        origin_fence: 1,
        sandbox: "sandbox-a",
        generation: 2,
        boot: "boot-a",
        home: "home-a",
        workspace: Some("workspace-a"),
    };
    let qualified =
        |row| removed_checkout_provenance_matches(row, "sandbox-a", "workspace-a", "home-a");
    assert!(qualified(observed));
    for invalid in [
        RemovedCheckoutProvenance {
            origin_fence: 2,
            ..observed
        },
        RemovedCheckoutProvenance {
            sandbox: "sandbox-b",
            ..observed
        },
        RemovedCheckoutProvenance {
            generation: 0,
            ..observed
        },
        RemovedCheckoutProvenance {
            boot: "",
            ..observed
        },
        RemovedCheckoutProvenance {
            home: "home-b",
            ..observed
        },
        RemovedCheckoutProvenance {
            workspace: Some("workspace-b"),
            ..observed
        },
        RemovedCheckoutProvenance {
            workspace: None,
            ..observed
        },
    ] {
        assert!(!qualified(invalid));
    }
}

#[derive(Clone, Copy)]
struct Case {
    now: RemovedCheckout<'static>,
    receipt: StartupReceipt<'static>,
    process: OpenedProcess<'static>,
    entry: OpeningEntry<'static>,
    creating: CheckoutStage<'static>,
    ready: CheckoutStage<'static>,
}

const CASE: Case = Case {
    now: RemovedCheckout {
        agent: "agent",
        created_at: "created",
        operation: "operation",
        key: "key",
        original_branch: "cma/wt-1",
        opened_branch: "cma/wt-1-key",
        branch: "cma/wt-1-key",
        base_commit: "commit",
        identity: IDENTITY,
    },
    receipt: StartupReceipt {
        operation: "operation",
        fence: Some(3),
        provenance_fence: 3,
        created_at: Some("created"),
        request: Some("request"),
        kept_open: Some(true),
    },
    process: OpenedProcess {
        agent: "agent",
        key: "key",
        path: "/work/.worktrees/wt-1",
        branch: "cma/wt-1-key",
        base_commit: "commit",
        request: "request",
        conversation: "conversation",
        generation: 7,
    },
    entry: OpeningEntry {
        agent: "agent",
        opened: Some(("conversation", 7)),
    },
    creating: CheckoutStage {
        status: WorktreeStatus::Creating,
        branch: "cma/wt-1",
        base_commit: "commit",
        identity: IDENTITY,
    },
    ready: CheckoutStage {
        status: WorktreeStatus::Ready,
        branch: "cma/wt-1-key",
        base_commit: "commit",
        identity: IDENTITY,
    },
};

fn proved(case: &Case) -> bool {
    removed_checkout_opened(
        &case.now,
        &case.receipt,
        &case.process,
        &case.entry,
        &case.creating,
        &case.ready,
    )
}

#[test]
fn a_removed_checkout_needs_every_part_of_its_own_startup() {
    assert!(proved(&CASE));
    // A new checkout may not know its commit yet, and an old Agent may keep no Open.
    let mut early = CASE;
    early.creating.base_commit = "";
    early.receipt.kept_open = None;
    assert!(proved(&early));

    let changes: &[(&str, fn(&mut Case))] = &[
        ("agent", |case| case.now.agent = "other"),
        ("created at", |case| case.now.created_at = "other"),
        ("operation", |case| case.now.operation = "other"),
        ("key", |case| case.now.key = "other"),
        ("original branch", |case| case.now.original_branch = "other"),
        ("opened branch", |case| case.now.opened_branch = "other"),
        ("branch", |case| case.now.branch = "other"),
        ("commit", |case| case.now.base_commit = "other"),
        ("path", |case| case.now.identity.path = "other"),
        ("receipt operation", |case| case.receipt.operation = "other"),
        ("receipt fence", |case| case.receipt.fence = Some(4)),
        ("no receipt fence", |case| case.receipt.fence = None),
        ("provenance fence", |case| case.receipt.provenance_fence = 4),
        ("no receipt time", |case| case.receipt.created_at = None),
        ("receipt request", |case| {
            case.receipt.request = Some("other")
        }),
        ("no receipt request", |case| case.receipt.request = None),
        ("kept Open", |case| case.receipt.kept_open = Some(false)),
        ("process agent", |case| case.process.agent = "other"),
        ("process key", |case| case.process.key = "other"),
        ("process path", |case| case.process.path = "other"),
        ("process branch", |case| case.process.branch = "other"),
        ("process commit", |case| case.process.base_commit = "other"),
        ("process request", |case| case.process.request = "other"),
        ("conversation", |case| case.process.conversation = "other"),
        ("generation", |case| case.process.generation = 8),
        ("entry agent", |case| case.entry.agent = "other"),
        ("another entry", |case| case.entry.opened = None),
        ("first status", |case| {
            case.creating.status = WorktreeStatus::Ready
        }),
        ("first branch", |case| case.creating.branch = "other"),
        ("first commit", |case| case.creating.base_commit = "other"),
        ("first identity", |case| case.creating.identity.agent = None),
        ("ready status", |case| {
            case.ready.status = WorktreeStatus::Creating
        }),
        ("ready branch", |case| case.ready.branch = "other"),
        ("ready commit", |case| case.ready.base_commit = "other"),
        ("no ready commit", |case| case.ready.base_commit = ""),
        ("ready identity", |case| case.ready.identity.owner = "other"),
    ];
    for (name, change) in changes {
        let mut case = CASE;
        change(&mut case);
        assert!(!proved(&case), "{name}");
    }
}

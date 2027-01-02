use cma_operation_runner::original_open::*;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorktreeStatus},
};
use vstd::prelude::*;

verus! {

fn workspace() -> (row: OfflineWorkspace<'static>)
    ensures row == workspace_view(),
{
    OfflineWorkspace {
        id: "workspace", sandbox: "sandbox", owner: "owner", created_at: "created",
        name: "name", path: "/workspace", commit: Some("base"),
    }
}

spec fn workspace_view() -> OfflineWorkspace<'static> {
    OfflineWorkspace {
        id: "workspace", sandbox: "sandbox", owner: "owner", created_at: "created",
        name: "name", path: "/workspace", commit: Some("base"),
    }
}

fn checkout() -> (row: OfflineTree<'static>)
    ensures row == checkout_view(),
{
    OfflineTree {
        id: "tree", agent: Some("agent"), workspace: "workspace", sandbox: "sandbox",
        owner: "owner", name: "wt-3", path: "/workspace/.worktrees/wt-3", base: "base",
        status: WorktreeStatus::Creating, branch: "cma/wt-3",
    }
}

spec fn checkout_view() -> OfflineTree<'static> {
    OfflineTree {
        id: "tree", agent: Some("agent"), workspace: "workspace", sandbox: "sandbox",
        owner: "owner", name: "wt-3", path: "/workspace/.worktrees/wt-3", base: "base",
        status: WorktreeStatus::Creating, branch: "cma/wt-3",
    }
}

fn original_lease() -> (row: StartupLease<'static>)
    ensures row == original_lease_view(),
{
    StartupLease {
        id: "operation", kind: MajorOpKind::StartAgent, fence: 1, origin: 1,
        owner: "unclaimed", phase: OpExecPhase::Executing,
    }
}

spec fn original_lease_view() -> StartupLease<'static> {
    StartupLease {
        id: "operation", kind: MajorOpKind::StartAgent, fence: 1, origin: 1,
        owner: "unclaimed", phase: OpExecPhase::Executing,
    }
}

fn proof_row() -> (row: OpenProof<'static>)
    ensures row == proof_view(),
{
    OpenProof {
        key: "key", digest: "digest", agent: "agent", fence: 1,
        path: "/workspace/.worktrees/wt-3", branch: "cma/wt-3-key", base: "base",
    }
}

spec fn proof_view() -> OpenProof<'static> {
    OpenProof {
        key: "key", digest: "digest", agent: "agent", fence: 1,
        path: "/workspace/.worktrees/wt-3", branch: "cma/wt-3-key", base: "base",
    }
}

pub fn scope_keeps_all_locked_links_and_the_current_workspace_identity() {
    let workspace = workspace();
    let tree = checkout();
    let sandbox = OfflineParent { id: "sandbox", owner: "owner", status: SandboxStatus::Paused, runtime: false };
    let agent = OfflineAgent { id: "agent", workspace: "workspace", sandbox: "sandbox", owner: "owner", tree: "tree" };
    let ok = offline_open_scope(sandbox, workspace, workspace, agent, tree, true, true, true);
    let replaced = OfflineWorkspace { created_at: "replaced", ..workspace };
    let newer = offline_open_scope(sandbox, replaced, workspace, agent, tree, true, true, true);
    let other = OfflineTree { agent: Some("another"), ..tree };
    let wrong_link = offline_open_scope(sandbox, workspace, workspace, agent, other, true, true, true);
    let live = offline_open_scope(OfflineParent { runtime: true, ..sandbox }, workspace, workspace, agent, tree, true, true, true);
    let path = offline_open_scope(sandbox, workspace, workspace, agent, tree, true, true, false);
    let stale = offline_open_scope(sandbox, workspace, workspace, agent, tree, false, true, true);
    assert(ok && !newer && !wrong_link && !live && !path && !stale); // checks offline_open_scope_result as offline_open_scope_result with original_open_client::scope_keeps_all_locked_links_and_the_current_workspace_identity in original_open::scope_keeps_all_locked_links_and_the_current_workspace_identity
}

pub fn optional_open_text_preserves_absence_and_value() {
    let absent = offline_optional_text(None, None);
    let exact = offline_optional_text(Some("base"), Some("base"));
    let missing = offline_optional_text(Some("base"), None);
    let changed = offline_optional_text(Some("base"), Some("other"));
    assert(absent && exact && !missing && !changed); // checks offline_optional_text_result as offline_optional_text_result with original_open_client::optional_open_text_preserves_absence_and_value in original_open::optional_open_text_preserves_absence_and_value
}

pub fn published_startup_lease_wins_and_preserves_origin_bounds() {
    proof {
        reveal_strlit("operation");
        reveal_strlit("published");
    }
    let current = original_lease();
    let published = StartupLease { id: "published", fence: 5, origin: 2, ..current };
    let exact = offline_startup_lease(Some(published), Some(current));
    let chosen = offline_startup_lease(None, Some(current));
    let late_origin = offline_startup_lease(Some(StartupLease { origin: 6, ..published }), Some(current));
    let wrong_kind = offline_startup_lease(None, Some(StartupLease { kind: MajorOpKind::StopAgent, ..current }));
    let absent = offline_startup_lease(None, None);
    let ghost ordered = exact == Ok(Some(published)) && chosen == Ok(Some(current))
        && late_origin is Err && wrong_kind is Err && absent == Ok(None);
    assert(ordered); // checks offline_startup_lease_result as offline_startup_lease_result with original_open_client::published_startup_lease_wins_and_preserves_origin_bounds in original_open::published_startup_lease_wins_and_preserves_origin_bounds
}

pub fn only_the_original_unclaimed_startup_still_reserves_a_checkout() {
    proof {
        reveal_strlit("operation");
    }
    let first = original_lease();
    let unclaimed = offline_startup_unclaimed(first, "unclaimed");
    let claimed = offline_startup_unclaimed(StartupLease { owner: "worker", ..first }, "unclaimed");
    let advanced = offline_startup_unclaimed(StartupLease { fence: 2, ..first }, "unclaimed");
    let rollback = offline_startup_unclaimed(StartupLease { phase: OpExecPhase::FencingRollback, ..first }, "unclaimed");
    assert(unclaimed && !claimed && !advanced && !rollback); // checks offline_startup_unclaimed_result as offline_startup_unclaimed_result with original_open_client::only_the_original_unclaimed_startup_still_reserves_a_checkout in original_open::only_the_original_unclaimed_startup_still_reserves_a_checkout
}

pub fn pristine_removed_checkout_checks_all_journal_obligations() {
    let journal = OfflineStartupJournal { receiver: false, first_release: false, first_interruption: false };
    let bare = OfflineStartup { pin: false, publication: false, journal, lease_unclaimed: Some(true) };
    let missing = offline_open_pristine(WorktreeStatus::Removed, true, true, "cma/wt-3", "cma/wt-3", None);
    let pristine = offline_open_pristine(WorktreeStatus::Removed, true, true, "cma/wt-3", "cma/wt-3", Some(bare));
    let pinned = offline_open_pristine(WorktreeStatus::Removed, true, true, "cma/wt-3", "cma/wt-3", Some(OfflineStartup { pin: true, ..bare }));
    let interrupted = offline_open_pristine(WorktreeStatus::Removed, true, true, "cma/wt-3", "cma/wt-3", Some(OfflineStartup {
        journal: OfflineStartupJournal { first_interruption: true, ..journal }, ..bare
    }));
    let claimed = offline_open_pristine(WorktreeStatus::Removed, true, true, "cma/wt-3", "cma/wt-3", Some(OfflineStartup { lease_unclaimed: Some(false), ..bare }));
    let live = offline_open_pristine(WorktreeStatus::Creating, true, true, "cma/wt-3", "cma/wt-3", None);
    let wrong_branch = offline_open_pristine(WorktreeStatus::Removed, true, true, "cma/old", "cma/wt-3", None);
    assert(missing && pristine && !pinned && !interrupted && !claimed && !live && !wrong_branch); // checks offline_open_pristine_result as offline_open_pristine_result with original_open_client::pristine_removed_checkout_checks_all_journal_obligations in original_open::pristine_removed_checkout_checks_all_journal_obligations
}

pub fn dispatch_absence_checks_the_last_conversation_coordinate() {
    let clean = OfflineDispatch {
        original_open: false, work_lease: false, work_receipts: false, cleanup_debt: false,
        cleanup_hold: false, restart_order: false, skills: false, warm_conversation: false,
        live_skills: false, recovered_trees: false, ready: false, conversation: false,
        generation: false, active_turn: false, operation: false, queued: false,
    };
    let absent = offline_no_dispatch(clean);
    let queued = offline_no_dispatch(OfflineDispatch { queued: true, ..clean });
    let recovered = offline_no_dispatch(OfflineDispatch { recovered_trees: true, ..clean });
    let receipt = offline_no_dispatch(OfflineDispatch { original_open: true, ..clean });
    assert(absent && !queued && !recovered && !receipt); // checks offline_no_dispatch_result as offline_no_dispatch_result with original_open_client::dispatch_absence_checks_the_last_conversation_coordinate in original_open::dispatch_absence_checks_the_last_conversation_coordinate
}

pub fn pinned_open_preserves_the_original_branch_authority_and_proof() {
    proof {
        reveal_strlit("operation");
        reveal_strlit("base");
    }
    let pin = OpenPin {
        operation: "operation", origin: 1, key: "key", digest: "digest", sandbox: "sandbox",
        home: "home", workspace: Some("workspace"), tree: "tree", path: "/workspace/.worktrees/wt-3",
        branch: "cma/wt-3", agent: "agent", target_workspace: "name", target_tree: "wt-3", base: "base",
    };
    let workspace = workspace();
    let tree = checkout();
    let expected = OpenKey { effect: "key", unmaterialized: "cma/wt-3", materialized: "cma/wt-3-key" };
    let prior = proof_row();
    let lease = original_lease();
    let bare = offline_open_pin(pin, "home", workspace, tree, expected, Some(lease), Some(prior));
    let ready = OfflineTree { status: WorktreeStatus::Ready, branch: "cma/wt-3-key", ..tree };
    let opened = offline_open_pin(pin, "home", workspace, ready, expected, None, None);
    let ready_bare = offline_open_pin(pin, "home", workspace, OfflineTree { status: WorktreeStatus::Ready, ..tree }, expected, None, None);
    let removed = offline_open_pin(pin, "home", workspace, OfflineTree { status: WorktreeStatus::Removed, ..tree }, expected, None, None);
    let failed = offline_open_pin(pin, "home", workspace, OfflineTree { status: WorktreeStatus::Failed, ..ready }, expected, None, None);
    let home = offline_open_pin(pin, "other", workspace, tree, expected, None, None);
    let drift = offline_open_pin(pin, "home", workspace, tree, expected, None, Some(OpenProof { digest: "foreign", ..prior }));
    let substituted = offline_open_pin(pin, "home", workspace, tree, expected, Some(StartupLease { id: "other", ..lease }), None);
    let ghost exact = bare == Some("key") && opened == Some("key") && removed == Some("key")
        && ready_bare is None && failed is None && home is None && drift is None && substituted is None;
    assert(exact); // checks offline_open_pin_result as offline_open_pin_result with original_open_client::pinned_open_preserves_the_original_branch_authority_and_proof in original_open::pinned_open_preserves_the_original_branch_authority_and_proof
}

pub fn pinned_receipt_reads_the_conversation_only_for_both_exact_values() {
    let exact = offline_open_receipt_conversation("key", "digest", "key", "digest", Some("session"));
    let digest = offline_open_receipt_conversation("key", "digest", "key", "foreign", Some("session"));
    let key = offline_open_receipt_conversation("key", "digest", "foreign", "digest", Some("session"));
    let absent = offline_open_receipt_conversation("key", "digest", "key", "digest", None);
    assert(exact == Some("session") && digest is None && key is None && absent is None); // checks offline_open_receipt_result as offline_open_receipt_result with original_open_client::pinned_receipt_reads_the_conversation_only_for_both_exact_values in original_open::pinned_receipt_reads_the_conversation_only_for_both_exact_values
}

pub fn rejected_pin_precedes_publication_and_removed_pin_loses_no_key() {
    let invalid = offline_open_route(Err(()), true, WorktreeStatus::Removed);
    let published = offline_open_route(Ok(Some("key")), true, WorktreeStatus::Removed);
    let pending = offline_open_route(Ok(Some("key")), false, WorktreeStatus::Creating);
    let removed = offline_open_route(Ok(Some("key")), false, WorktreeStatus::Removed);
    let startup = offline_open_route(Ok(None), false, WorktreeStatus::Creating);
    let ghost exact = invalid is Conflict && published is ReadPublication && startup is CheckReservation
        && pending == OfflineOpenRoute::Pinned(Some("key")) && removed == OfflineOpenRoute::Pinned(None);
    assert(exact); // checks offline_open_route_result as offline_open_route_result with original_open_client::rejected_pin_precedes_publication_and_removed_pin_loses_no_key in original_open::rejected_pin_precedes_publication_and_removed_pin_loses_no_key
}

pub fn publication_needs_its_home_commit_and_no_current_lease() {
    proof {
        reveal_strlit("base");
        reveal_strlit("");
    }
    let workspace = workspace();
    let reserved = checkout();
    let ready = OfflineTree { status: WorktreeStatus::Ready, ..reserved };
    let accepted = offline_published_entry(false, "home", "home", workspace, ready, ready);
    let live = offline_published_entry(true, "home", "home", workspace, ready, ready);
    let moved = offline_published_entry(false, "old", "home", workspace, ready, ready);
    let stale = offline_published_entry(false, "home", "home", workspace, ready, OfflineTree { base: "", ..ready });
    let unready = offline_published_entry(false, "home", "home", workspace, reserved, ready);
    let changed = offline_published_entry(false, "home", "home", OfflineWorkspace { commit: None, ..workspace }, ready, ready);
    assert(accepted && !live && !moved && !stale && !unready && !changed); // checks offline_published_entry_result as offline_published_entry_result with original_open_client::publication_needs_its_home_commit_and_no_current_lease in original_open::publication_needs_its_home_commit_and_no_current_lease
}

pub fn checkout_identity_keeps_every_field_except_status_and_branch() {
    let original = checkout();
    let ready = OfflineTree { status: WorktreeStatus::Ready, branch: "other", ..original };
    let same = offline_same_checkout(original, ready);
    let owner = offline_same_checkout(original, OfflineTree { owner: "other", ..ready });
    let child = offline_same_checkout(original, OfflineTree { agent: None, ..ready });
    let base = offline_same_checkout(original, OfflineTree { base: "other", ..ready });
    assert(same && !owner && !child && !base); // checks offline_same_checkout_result as offline_same_checkout_result with original_open_client::checkout_identity_keeps_every_field_except_status_and_branch in original_open::checkout_identity_keeps_every_field_except_status_and_branch
}

pub fn published_checkout_returns_only_its_exact_original_receipt_key() {
    let source = checkout();
    let ready = OfflineTree { status: WorktreeStatus::Ready, branch: "cma/wt-3-key", ..source };
    let proof = proof_row();
    let state = PublishedCheckout {
        source, ready, current: ready, proof,
        expected: OpenKey { effect: "key", unmaterialized: "cma/wt-3", materialized: "cma/wt-3-key" },
        agent: "agent", fence: 1, receipt: PublishedOpenReceipt::Exact,
    };
    let exact = offline_published_checkout(state);
    let removed = offline_published_checkout(PublishedCheckout { current: OfflineTree { status: WorktreeStatus::Removed, ..ready }, ..state });
    let wrong = offline_published_checkout(PublishedCheckout { proof: OpenProof { fence: 2, ..proof }, ..state });
    let missing = offline_published_checkout(PublishedCheckout { receipt: PublishedOpenReceipt::ConstructionRefused, ..state });
    let no_stored = offline_published_checkout(PublishedCheckout { receipt: PublishedOpenReceipt::StoredAbsent, ..state });
    let drift = offline_published_checkout(PublishedCheckout { receipt: PublishedOpenReceipt::Mismatch, ..state });
    let replaced = offline_published_checkout(PublishedCheckout { source: OfflineTree { path: "/another", ..source }, ..state });
    assert(exact == Ok(Some("key")) && removed == Ok(None) && wrong is Err && missing is Err && no_stored == Ok(Some("key")) && drift is Err && replaced is Err); // checks offline_published_checkout_result as offline_published_checkout_result with original_open_client::published_checkout_returns_only_its_exact_original_receipt_key in original_open::published_checkout_returns_only_its_exact_original_receipt_key
}

pub fn reserved_checkout_requires_the_original_unclaimed_and_empty_journal() {
    proof {
        reveal_strlit("base");
        reveal_strlit("");
    }
    let workspace = workspace();
    let tree = checkout();
    let journal = OfflineStartupJournal { receiver: false, first_release: false, first_interruption: false };
    let exact = offline_open_reserved(workspace, tree, "cma/wt-3", journal, true, true);
    let empty_base = offline_open_reserved(workspace, OfflineTree { base: "", ..tree }, "cma/wt-3", journal, true, true);
    let held = offline_open_reserved(workspace, tree, "cma/wt-3", journal, false, true);
    let dispatched = offline_open_reserved(workspace, tree, "cma/wt-3", journal, true, false);
    let release = offline_open_reserved(workspace, tree, "cma/wt-3", OfflineStartupJournal { first_release: true, ..journal }, true, true);
    assert(exact && empty_base && !held && !dispatched && !release); // checks offline_open_reserved_result as offline_open_reserved_result with original_open_client::reserved_checkout_requires_the_original_unclaimed_and_empty_journal in original_open::reserved_checkout_requires_the_original_unclaimed_and_empty_journal
}

pub fn original_receipt_requires_the_authority_floor_and_runtime_generation() {
    let floor = original_open_receipt_start(3, 3, 1);
    let advanced = original_open_receipt_start(4, 3, 1);
    let old = original_open_receipt_start(2, 3, 1);
    let no_runtime = original_open_receipt_start(3, 3, 0);
    assert(floor && advanced && !old && !no_runtime); // checks original_open_receipt_start_result as original_open_receipt_start_result with original_open_client::original_receipt_requires_the_authority_floor_and_runtime_generation in original_open::original_receipt_requires_the_authority_floor_and_runtime_generation
}

pub fn original_receipt_keeps_the_numbered_and_historical_identities() {
    let original = NumberedOpenReceipt { origin: 1, admitted_operation_nonblank: true,
        conversation_nonblank: true, conversation: "conv", expected_effect: "effect" };
    let numbered = OriginalOpenIdentity::Numbered(original);
    let exact = original_open_receipt_identity("effect", "conv", numbered);
    let changed = original_open_receipt_identity("effect", "other", numbered);
    let wrong = original_open_receipt_identity("other", "conv", numbered);
    let missing = original_open_receipt_identity("effect", "conv", OriginalOpenIdentity::Numbered(NumberedOpenReceipt { origin: 0, ..original }));
    let legacy = original_open_receipt_identity("old", "other", OriginalOpenIdentity::Legacy("old"));
    let disguised = original_open_receipt_identity("old", "conv", numbered);
    assert(exact && !changed && !wrong && !missing && legacy && !disguised); // checks original_open_receipt_identity_result as original_open_receipt_identity_result with original_open_client::original_receipt_keeps_the_numbered_and_historical_identities in original_open::original_receipt_keeps_the_numbered_and_historical_identities
}

pub fn pin_receipt_refuses_before_publication(captured: &u64)
    requires *captured == 7,
{
    let valid = |row: &u64, conversation: &str| -> (matches: bool)
        ensures matches == (*row == 7 && conversation@ == "session"@),
    {
        *row == 7 && conversation == "session"
    };
    let exact = offline_pinned_receipt("key", "digest", Some(StoredOpenReceipt {
        record: captured, key: "key", digest: "digest",
    }), Some("session"), valid);
    let invalid = offline_pinned_receipt("key", "digest", Some(StoredOpenReceipt {
        record: captured, key: "key", digest: "digest",
    }), Some("other"), valid);
    let unreachable = |_: &u64, _: &str| -> (answer: bool)
        requires false,
    {
        false
    };
    let wrong = offline_pinned_receipt("key", "digest", Some(StoredOpenReceipt {
        record: captured, key: "key", digest: "foreign",
    }), Some("session"), unreachable);
    let no_conversation = offline_pinned_receipt("key", "digest", Some(StoredOpenReceipt {
        record: captured, key: "key", digest: "digest",
    }), None, unreachable);
    let absent = offline_pinned_receipt("key", "digest", None, Some("session"), unreachable);
    assert(exact is Ok && invalid is Err && wrong is Err && no_conversation is Err && absent is Ok); // checks offline_pinned_receipt_result as offline_pinned_receipt_result with original_open_client::pin_receipt_refuses_before_publication in original_open::pin_receipt_refuses_before_publication
}

pub fn publication_compares_the_whole_optional_receipts(record: &(u64, u64), changed: &(u64, u64))
    requires record.0 == changed.0, record.1 != changed.1,
{
    let equal = |stored: &(u64, u64), constructed: &(u64, u64)| -> (same: bool)
        ensures same == (*stored == *constructed),
    {
        stored.0 == constructed.0 && stored.1 == constructed.1
    };
    let exact = compare_published_open_receipt(Some(record), Some(record), equal);
    let mismatch = compare_published_open_receipt(Some(record), Some(changed), equal);
    let absent = compare_published_open_receipt(Some(record), None, equal);
    let failed = compare_published_open_receipt(None, Some(record), equal);
    let both_absent = compare_published_open_receipt(None, None, equal);
    assert(exact is Exact && mismatch is Mismatch && absent is StoredAbsent && failed is ConstructionRefused && both_absent is ConstructionRefused); // checks published_open_receipt_result as published_open_receipt_result with original_open_client::publication_compares_the_whole_optional_receipts in original_open::publication_compares_the_whole_optional_receipts
}

pub fn receipt_metadata_precedes_effect_identity(digest: &str, time: &str, malformed_digest: &str, malformed_time: &str)
    requires
        original_open_receipt_fields(digest, time),
        !original_open_receipt_fields(malformed_digest, time),
        !original_open_receipt_fields(digest, malformed_time),
{
    let exact = original_open_receipt_validation(digest, time, || -> (matches: bool)
        ensures original_open_receipt_identity_result("effect", "session", OriginalOpenIdentity::Legacy("effect"), matches),
    {
        original_open_receipt_identity("effect", "session", OriginalOpenIdentity::Legacy("effect"))
    });
    let mismatch = original_open_receipt_validation(digest, time, || -> (matches: bool)
        ensures original_open_receipt_identity_result("different", "session", OriginalOpenIdentity::Legacy("effect"), matches),
    {
        original_open_receipt_identity("different", "session", OriginalOpenIdentity::Legacy("effect"))
    });
    let unreachable = || -> (answer: bool)
        requires false,
    {
        false
    };
    let bad_digest = original_open_receipt_validation(malformed_digest, time, unreachable);
    let bad_time = original_open_receipt_validation(digest, malformed_time, unreachable);
    assert(exact && !mismatch && !bad_digest && !bad_time); // checks original_open_receipt_validation_result as original_open_receipt_validation_result with original_open_client::receipt_metadata_precedes_effect_identity in original_open::receipt_metadata_precedes_effect_identity
}

/// The same inputs have one answer.
proof fn offline_pinned_receipt_result_has_one_answer<'a, R, F: FnOnce(&'a R, &'a str) -> bool>(
    pin_key: &str, pin_digest: &str, receipt: Option<StoredOpenReceipt<'a, R>>, conversation: Option<&'a str>, validate: F, one: Result<(), ()>, other: Result<(), ()>,
)
    requires
        offline_pinned_receipt_has_one_answer(pin_key, pin_digest, receipt, conversation, validate),
        offline_pinned_receipt_result(pin_key, pin_digest, receipt, conversation, validate, one),
        offline_pinned_receipt_result(pin_key, pin_digest, receipt, conversation, validate, other),
    ensures
        one == other,
{
    if let (Some(stored), Some(retained)) = (receipt, conversation) {
        if pin_key@ == stored.key@ && pin_digest@ == stored.digest@ {
            let args = (stored.record, retained);
            assert(validate.ensures(args, one == Ok(())));
            assert(validate.ensures(args, other == Ok(())));
            assert((one == Ok(())) == (other == Ok(())));
        }
    }
}

/// The same inputs have one answer.
proof fn compare_published_open_receipt_has_one_answer<'a, R, F: FnOnce(&'a R, &'a R) -> bool>(
    constructed: Option<&'a R>, stored: Option<&'a R>, same: F, one: PublishedOpenReceipt, other: PublishedOpenReceipt,
)
    requires
        published_open_receipt_comparison_ready(constructed, stored, same),
        published_open_receipt_result(constructed, stored, one),
        published_open_receipt_result(constructed, stored, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn original_open_receipt_validation_has_one_answer<F: FnOnce() -> bool>(
    digest: &str, completed_at: &str, identity: F, one: bool, other: bool,
)
    requires
        original_open_identity_has_one_answer(digest, completed_at, identity),
        original_open_receipt_validation_result(digest, completed_at, identity, one),
        original_open_receipt_validation_result(digest, completed_at, identity, other),
    ensures
        one == other,
{
}


}

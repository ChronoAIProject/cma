use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::slot_process_plan::*;

#[test]
fn slot_branch_marker_contract() {
    let marker = slot_branch_marker("op");
    assert!(marker.prefix == "CMA slot " && marker.operation == "op");
}

#[test]
fn slot_worktree_name_contract() {
    let same = slot_worktree_name(b"a", b"b", b"a", b"b");
    let other = slot_worktree_name(b"a", b"b", b"a", b"c");
    assert!(same && !other);
}

#[test]
fn slot_worktree_evidence_contract() {
    let exact = slot_worktree_evidence(None, b"a", b"a");
    let other = slot_worktree_evidence(None, b"a", b"b");
    let duplicate = slot_worktree_evidence(Some(false), b"a", b"a");
    assert!(exact == Ok(true) && other == Ok(false) && duplicate == Err(()));
}

#[test]
fn slot_stop_scope_contract() {
    let slot = slot_stop_scope(AgentStopScope::AgentSlot);
    let credential = slot_stop_scope(AgentStopScope::Credential);
    let sandbox = slot_stop_scope(AgentStopScope::Sandbox);
    let workspace = slot_stop_scope(AgentStopScope::Workspace);
    assert!(slot && workspace && !credential && !sandbox);
}

#[test]
fn slot_restart_effects_contract() {
    let dormant = slot_restart_effects(true, 1u64, 2u64, 3u64);
    let active = slot_restart_effects(false, 1u64, 2u64, 3u64);
    assert!(
        dormant
            == [
                AgentRestartEffect::Stop(1),
                AgentRestartEffect::Reopen(2, 3)
            ]
            && active == [AgentRestartEffect::Reopen(2, 3), AgentRestartEffect::Done]
    );
}

#[test]
fn slot_writer_view_contract() {
    let same = slot_writer_view(
        Some(SlotWriterView {
            boot: "a",
            operation: b"x",
        }),
        "a",
        b"x",
    );
    let other = slot_writer_view(
        Some(SlotWriterView {
            boot: "b",
            operation: b"x",
        }),
        "a",
        b"x",
    );
    let missing = slot_writer_view(None, "a", b"x");
    assert!(same && !other && !missing);
}

#[test]
fn slot_writer_plan_contract() {
    let prior = slot_writer_plan(
        false,
        Some(SlotWriterView {
            boot: "a",
            operation: b"x",
        }),
        "b",
        b"y",
    );
    let refused = slot_writer_plan(true, None, "b", b"y");
    let fresh = slot_writer_plan(false, None, "b", b"y");
    assert!(
        prior == SlotWriterPlan::AuditPriorBoot("a")
            && refused == SlotWriterPlan::Refuse
            && fresh == SlotWriterPlan::Proceed
    );
}

#[test]
fn slot_early_writer_contract() {
    let missing = slot_early_writer(&None::<u64>);
    let held = slot_early_writer(&Some(1u64));
    assert!(missing && !held);
}

#[test]
fn slot_spawn_releases_writer_contract() {
    let native = slot_spawn_releases_writer(Some(1));
    let unknown = slot_spawn_releases_writer(None);
    assert!(native && !unknown);
}

#[test]
fn slot_spawn_directory_contract() {
    let late = slot_spawn_directory(true, 1u64, 2u64);
    let early = slot_spawn_directory(false, 1u64, 2u64);
    assert!(late == 1 && early == 2);
}

#[test]
fn slot_spawn_custody_contract() {
    let verified = slot_spawn_custody::<u64, u64, u64>(Some(Ok(1)), 2);
    let failed = slot_spawn_custody::<u64, u64, u64>(Some(Err(3)), 2);
    let absent = slot_spawn_custody::<u64, u64, u64>(None, 2);
    assert!(
        verified == SlotSpawnCustody::Verified(1)
            && failed == SlotSpawnCustody::Unconfirmed(2)
            && absent == SlotSpawnCustody::Unconfirmed(2)
    );
}

#[test]
fn slot_launch_environment_contract() {
    let overlay = slot_launch_environment(1u64, 2u64);
    assert!(overlay.home == ("HOME", 1) && overlay.browser == ("CMA_BROWSER_SOCKET", 2));
}

#[test]
fn slot_stop_receipt_contract() {
    let receipt = slot_stop_receipt(1u64, 2u64);
    assert!(receipt.operation == 1 && receipt.slot == 2 && receipt.live_processes == 0);
}

#[test]
fn slot_receipt_operation_contract() {
    let same = slot_receipt_operation(Some(b"a"), b"a");
    let other = slot_receipt_operation(Some(b"b"), b"a");
    let absent = slot_receipt_operation(None, b"a");
    assert!(same && !other && !absent);
}

#[test]
fn slot_incarnation_contract() {
    let exact =
        slot_incarnation(b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let short = slot_incarnation(b"aa");
    let upper =
        slot_incarnation(b"Aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    assert!(exact && !short && !upper);
}

#[test]
fn slot_receipt_resources_contract() {
    let expected = SlotReceiptResources {
        slot: b"s",
        worktree: b"w",
        branch: b"b",
        base: b"c",
        home: b"h",
    };
    let other = SlotReceiptResources {
        slot: b"s",
        worktree: b"w",
        branch: b"b",
        base: b"c",
        home: b"z",
    };
    let exact = slot_receipt_resources(Some(expected), expected);
    let foreign = slot_receipt_resources(Some(other), expected);
    let missing = slot_receipt_resources(None, expected);
    assert!(exact && !foreign && !missing);
}

#[test]
fn slot_registration_fallback_contract() {
    let observed = Some(2u64);
    let add = slot_registration_fallback(&None, &observed);
    let retain = slot_registration_fallback(&Some(3u64), &observed);
    assert!(add == Some(&2u64) && retain.is_none());
}

#[test]
fn slot_preparation_cleanup_contract() {
    let claimed = slot_preparation_cleanup(true, 7u64);
    let fresh = slot_preparation_cleanup(false, 7u64);
    assert!(claimed == Some(7) && fresh == None);
}

#[test]
fn slot_registration_path_contract() {
    let root = [PathPart::Root];
    let child = [PathPart::Root, PathPart::Normal(b"child")];
    let match_root = slot_registration_path(Some(&root), &root);
    let different = slot_registration_path(Some(&child), &root);
    let other = [PathPart::Normal(b"other")];
    let wrong = slot_registration_path(Some(&other), &root);
    let missing = slot_registration_path(None, &root);
    assert!(match_root && !different && !wrong && !missing);
}

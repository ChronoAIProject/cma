use cma_runtime::slot_process_plan::*;
use cma_runtime::filesystem_rules::PathPart;

use cma_runtime::enforcement::same_bytes;
use cma_runtime::filesystem_rules::{path_part_matches, path_window};
use vstd::prelude::*;

verus! {

pub fn check_marker() {
    let marker = slot_branch_marker("op");
    assert(marker.prefix@ == "CMA slot "@ && marker.operation@ == "op"@); // checks slot_branch_marker_rule as agentproc-marker with slot_process_plan_client::check_marker in slot_process_plan::slot_branch_marker_contract
}

pub fn check_name() {
    proof { reveal_byteslit(b"a"); reveal_byteslit(b"b"); reveal_byteslit(b"c"); }
    assert(same_bytes(b"a"@, b"a"@));
    assert(same_bytes(b"b"@, b"b"@));
    assert(same_bytes(b"c"@, b"c"@));
    assert(b"b"@[0] != b"c"@[0]);
    assert(b"c"@.len() > 0);
    assert(!same_bytes(b"b"@, b"c"@)) by {
        if same_bytes(b"b"@, b"c"@) {
            assert(b"b"@[0int + 0int] == b"c"@[0]);
        }
    }
    let same = slot_worktree_name(b"a", b"b", b"a", b"b");
    let other = slot_worktree_name(b"a", b"b", b"a", b"c");
    assert(same && !other); // checks slot_worktree_name_rule as agentproc-name with slot_process_plan_client::check_name in slot_process_plan::slot_worktree_name_contract
}

pub fn check_evidence() {
    proof { reveal_byteslit(b"a"); reveal_byteslit(b"b"); }
    assert(same_bytes(b"a"@, b"a"@));
    assert(same_bytes(b"b"@, b"b"@));
    assert(b"a"@[0] != b"b"@[0]);
    assert(b"b"@.len() > 0);
    assert(!same_bytes(b"a"@, b"b"@)) by {
        if same_bytes(b"a"@, b"b"@) {
            assert(b"a"@[0int + 0int] == b"b"@[0]);
        }
    }
    let exact = slot_worktree_evidence(None, b"a", b"a");
    let other = slot_worktree_evidence(None, b"a", b"b");
    let duplicate = slot_worktree_evidence(Some(false), b"a", b"a");
    assert(exact == Ok(true) && other == Ok(false) && duplicate == Err(())); // checks slot_worktree_evidence_rule as agentproc-evidence with slot_process_plan_client::check_evidence in slot_process_plan::slot_worktree_evidence_contract
}

pub fn check_scope() {
    let slot = slot_stop_scope(AgentStopScope::AgentSlot);
    let credential = slot_stop_scope(AgentStopScope::Credential);
    let sandbox = slot_stop_scope(AgentStopScope::Sandbox);
    let workspace = slot_stop_scope(AgentStopScope::Workspace);
    assert(slot && workspace && !credential && !sandbox); // checks slot_stop_scope_rule as agentproc-scope with slot_process_plan_client::check_scope in slot_process_plan::slot_stop_scope_contract
}

pub fn check_restart() {
    let dormant = slot_restart_effects(true, 1u64, 2u64, 3u64);
    let active = slot_restart_effects(false, 1u64, 2u64, 3u64);
    assert(dormant@[0] == AgentRestartEffect::Stop(1) && dormant@[1] == AgentRestartEffect::Reopen(2, 3) && active@[0] == AgentRestartEffect::Reopen(2, 3) && active@[1] is Done); // checks slot_restart_effects_rule as agentproc-restart with slot_process_plan_client::check_restart in slot_process_plan::slot_restart_effects_contract
}

pub fn check_writer() {
    proof { reveal_byteslit(b"x"); }
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(same_bytes(b"x"@, b"x"@));
    let same = slot_writer_view(Some(SlotWriterView { boot: "a", operation: b"x" }), "a", b"x");
    let other = slot_writer_view(Some(SlotWriterView { boot: "b", operation: b"x" }), "a", b"x");
    let missing = slot_writer_view(None, "a", b"x");
    assert(same && !other && !missing); // checks slot_writer_view_rule as agentproc-writer with slot_process_plan_client::check_writer in slot_process_plan::slot_writer_view_contract
}

pub fn check_plan() {
    proof { reveal_byteslit(b"x"); reveal_byteslit(b"y"); }
    let prior = slot_writer_plan(false, Some(SlotWriterView { boot: "a", operation: b"x" }), "b", b"y");
    let refused = slot_writer_plan(true, None, "b", b"y");
    let fresh = slot_writer_plan(false, None, "b", b"y");
    assert((prior matches SlotWriterPlan::AuditPriorBoot(boot) && boot@ == "a"@) && refused is Refuse && fresh is Proceed); // checks slot_writer_plan_rule as agentproc-plan with slot_process_plan_client::check_plan in slot_process_plan::slot_writer_plan_contract
}

pub fn check_early() {
    let missing = slot_early_writer(&None::<u64>);
    let held = slot_early_writer(&Some(1u64));
    assert(missing && !held); // checks slot_early_writer_rule as agentproc-early with slot_process_plan_client::check_early in slot_process_plan::slot_early_writer_contract
}

pub fn check_release() {
    let native = slot_spawn_releases_writer(Some(1));
    let unknown = slot_spawn_releases_writer(None);
    assert(native && !unknown); // checks slot_spawn_releases_writer_rule as agentproc-release with slot_process_plan_client::check_release in slot_process_plan::slot_spawn_releases_writer_contract
}

pub fn check_directory() {
    let late = slot_spawn_directory(true, 1u64, 2u64);
    let early = slot_spawn_directory(false, 1u64, 2u64);
    assert(late == 1 && early == 2); // checks slot_spawn_directory_rule as agentproc-directory with slot_process_plan_client::check_directory in slot_process_plan::slot_spawn_directory_contract
}

pub fn check_custody() {
    let verified = slot_spawn_custody::<u64, u64, u64>(Some(Ok(1)), 2);
    let failed = slot_spawn_custody::<u64, u64, u64>(Some(Err(3)), 2);
    let absent = slot_spawn_custody::<u64, u64, u64>(None, 2);
    assert(verified == SlotSpawnCustody::Verified(1) && failed == SlotSpawnCustody::Unconfirmed(2) && absent == SlotSpawnCustody::Unconfirmed(2)); // checks slot_spawn_custody_rule as agentproc-custody with slot_process_plan_client::check_custody in slot_process_plan::slot_spawn_custody_contract
}

pub fn check_environment() {
    let overlay = slot_launch_environment(1u64, 2u64);
    assert(overlay.home.0@ == "HOME"@ && overlay.home.1 == 1 && overlay.browser.0@ == "CMA_BROWSER_SOCKET"@ && overlay.browser.1 == 2); // checks slot_launch_environment_rule as agentproc-environment with slot_process_plan_client::check_environment in slot_process_plan::slot_launch_environment_contract
}

pub fn check_stopped() {
    let receipt = slot_stop_receipt(1u64, 2u64);
    assert(receipt.operation == 1 && receipt.slot == 2 && receipt.live_processes == 0); // checks slot_stop_receipt_rule as agentproc-stopped with slot_process_plan_client::check_stopped in slot_process_plan::slot_stop_receipt_contract
}

pub fn check_operation() {
    proof { reveal_byteslit(b"a"); reveal_byteslit(b"b"); }
    assert(same_bytes(b"a"@, b"a"@));
    assert(same_bytes(b"b"@, b"b"@));
    assert(b"b"@[0] != b"a"@[0]);
    assert(b"a"@.len() > 0);
    assert(!same_bytes(b"b"@, b"a"@)) by {
        if same_bytes(b"b"@, b"a"@) {
            assert(b"b"@[0int + 0int] == b"a"@[0]);
        }
    }
    let same = slot_receipt_operation(Some(b"a"), b"a");
    let other = slot_receipt_operation(Some(b"b"), b"a");
    let absent = slot_receipt_operation(None, b"a");
    assert(same && !other && !absent); // checks slot_receipt_operation_rule as agentproc-operation with slot_process_plan_client::check_operation in slot_process_plan::slot_receipt_operation_contract
}

pub fn check_incarnation() {
    proof { reveal_byteslit(b"Aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"); reveal_byteslit(b"aa"); reveal_byteslit(b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"); }
    assert(forall|i: int| 0 <= i < 64 ==> #[trigger] b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"@[i] == 97u8);
    assert(b"Aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"@[0] == 65u8);
    let exact = slot_incarnation(b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let short = slot_incarnation(b"aa");
    let upper = slot_incarnation(b"Aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    assert(exact && !short && !upper); // checks slot_incarnation_rule as agentproc-incarnation with slot_process_plan_client::check_incarnation in slot_process_plan::slot_incarnation_contract
}

pub fn check_resources() {
    proof { reveal_byteslit(b"b"); reveal_byteslit(b"c"); reveal_byteslit(b"h"); reveal_byteslit(b"s"); reveal_byteslit(b"w"); reveal_byteslit(b"z"); }
    assert(same_bytes(b"b"@, b"b"@));
    assert(same_bytes(b"c"@, b"c"@));
    assert(same_bytes(b"h"@, b"h"@));
    assert(same_bytes(b"s"@, b"s"@));
    assert(same_bytes(b"w"@, b"w"@));
    assert(same_bytes(b"z"@, b"z"@));
    assert(b"z"@[0] != b"h"@[0]);
    assert(b"h"@.len() > 0);
    assert(!same_bytes(b"z"@, b"h"@)) by {
        if same_bytes(b"z"@, b"h"@) {
            assert(b"z"@[0int + 0int] == b"h"@[0]);
        }
    }
    let expected = SlotReceiptResources { slot: b"s", worktree: b"w", branch: b"b", base: b"c", home: b"h" };
    let other = SlotReceiptResources { slot: b"s", worktree: b"w", branch: b"b", base: b"c", home: b"z" };
    let exact = slot_receipt_resources(Some(expected), expected);
    let foreign = slot_receipt_resources(Some(other), expected);
    let missing = slot_receipt_resources(None, expected);
    assert(exact && !foreign && !missing); // checks slot_receipt_resources_rule as agentproc-resources with slot_process_plan_client::check_resources in slot_process_plan::slot_receipt_resources_contract
}

pub fn check_fallback() {
    let observed = Some(2u64);
    let add = slot_registration_fallback(&None, &observed);
    let retain = slot_registration_fallback(&Some(3u64), &observed);
    assert(add == Some(&2u64) && retain is None); // checks slot_registration_fallback_rule as agentproc-fallback with slot_process_plan_client::check_fallback in slot_process_plan::slot_registration_fallback_contract
}

pub fn check_cleanup() {
    let claimed = slot_preparation_cleanup(true, 7u64);
    let fresh = slot_preparation_cleanup(false, 7u64);
    assert(claimed == Some(7) && fresh == None); // checks slot_preparation_cleanup_rule as agentproc-cleanup with slot_process_plan_client::check_cleanup in slot_process_plan::slot_preparation_cleanup_contract
}

pub fn check_registration() {
    proof { reveal_byteslit(b"child"); reveal_byteslit(b"other"); }
    let root = [PathPart::Root];
    let child = [PathPart::Root, PathPart::Normal(b"child")];
    let match_root = slot_registration_path(Some(&root), &root);
    let different = slot_registration_path(Some(&child), &root);
    let other = [PathPart::Normal(b"other")];
    let wrong = slot_registration_path(Some(&other), &root);
    let missing = slot_registration_path(None, &root);
    assert(other@[0] is Normal && root@[0] is Root);
    assert(!path_window(other@, 0, root@, 0, 1)) by {
        if path_window(other@, 0, root@, 0, 1) {
            assert(path_part_matches(other@[0int + 0int], root@[0int + 0int]));
        }
    }
    assert(match_root && !different && !wrong && !missing); // checks slot_registration_path_rule as agentproc-registration with slot_process_plan_client::check_registration in slot_process_plan::slot_registration_path_contract
}

}

use cma_core_store::sandbox_transactions::command_revival_rules::{
    revival_is_confirmed, revival_needs_member, revival_proof_holds, revival_receipt_is_left,
};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub fn only_a_paused_sandbox_needs_a_member() {
        let paused = revival_needs_member(SandboxStatus::Paused, true);
        let unrouted = revival_needs_member(SandboxStatus::Paused, false);
        let running = revival_needs_member(SandboxStatus::Reviving, true);
        assert(paused && !unrouted && !running); // checks revival_member_rule with command_revival_client::only_a_paused_sandbox_needs_a_member in command_revival::only_a_paused_sandbox_needs_a_member
    }

    pub fn a_commit_needs_a_current_proof<T, E>(current: T, expired: E) {
        let held = revival_proof_holds(Some(Ok::<T, E>(current)));
        let late = revival_proof_holds(Some(Err::<T, E>(expired)));
        let bare = revival_proof_holds(None::<Result<T, E>>);
        assert(held && !late && bare); // checks revival_proof_rule with command_revival_client::a_commit_needs_a_current_proof in command_revival::a_commit_needs_a_current_proof
    }

    pub fn a_receipt_is_left_on_one_command() {
        let left = revival_receipt_is_left(1, 1);
        let missed = revival_receipt_is_left(0, 0);
        let unchanged = revival_receipt_is_left(1, 0);
        let several = revival_receipt_is_left(2, 1);
        assert(left && !missed && !unchanged && !several); // checks revival_receipt_rule with command_revival_client::a_receipt_is_left_on_one_command in command_revival::a_receipt_is_left_on_one_command
    }

    pub fn a_save_without_a_command_needs_no_receipt() {
        let bare = revival_is_confirmed(None);
        let own = revival_is_confirmed(Some(true));
        let foreign = revival_is_confirmed(Some(false));
        assert(bare && own && !foreign); // checks revival_confirmed_rule with command_revival_client::a_save_without_a_command_needs_no_receipt in command_revival::a_save_without_a_command_needs_no_receipt
    }
}

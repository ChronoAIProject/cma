use cma_core_store::sandbox_transactions::receipt_reconciliation::{receipt_reconciles, ReceiptReadback};
use vstd::prelude::*;

verus! {

pub fn a_receipt_requires_every_written_part() {
    let created = receipt_reconciles(ReceiptReadback::Create { worktree_matches: true, agent_matches: true, event_stored: true });
    let foreign_children = receipt_reconciles(ReceiptReadback::Create { worktree_matches: false, agent_matches: true, event_stored: true });
    let foreign_agent = receipt_reconciles(ReceiptReadback::Create { worktree_matches: true, agent_matches: false, event_stored: true });
    let missing_create_event = receipt_reconciles(ReceiptReadback::Create { worktree_matches: true, agent_matches: true, event_stored: false });
    let saved = receipt_reconciles(ReceiptReadback::SaveSandbox { repair_matches: true, revival_matches: true, sandbox_matches: true, event_stored: true });
    let foreign_repair = receipt_reconciles(ReceiptReadback::SaveSandbox { repair_matches: false, revival_matches: true, sandbox_matches: true, event_stored: true });
    let foreign_command = receipt_reconciles(ReceiptReadback::SaveSandbox { repair_matches: true, revival_matches: false, sandbox_matches: true, event_stored: true });
    let foreign_sandbox = receipt_reconciles(ReceiptReadback::SaveSandbox { repair_matches: true, revival_matches: true, sandbox_matches: false, event_stored: true });
    let missing_save_event = receipt_reconciles(ReceiptReadback::SaveSandbox { repair_matches: true, revival_matches: true, sandbox_matches: true, event_stored: false });
    let workspace = receipt_reconciles(ReceiptReadback::SaveWorkspace { workspace_matches: true, event_stored: true, retirement_matches: None });
    let retired = receipt_reconciles(ReceiptReadback::SaveWorkspace { workspace_matches: true, event_stored: true, retirement_matches: Some(true) });
    let foreign_workspace = receipt_reconciles(ReceiptReadback::SaveWorkspace { workspace_matches: false, event_stored: true, retirement_matches: Some(true) });
    let missing_workspace_event = receipt_reconciles(ReceiptReadback::SaveWorkspace { workspace_matches: true, event_stored: false, retirement_matches: Some(true) });
    let missing_seal = receipt_reconciles(ReceiptReadback::SaveWorkspace { workspace_matches: true, event_stored: true, retirement_matches: Some(false) });
    assert(created && !foreign_children && !foreign_agent && !missing_create_event && saved && !foreign_repair && !foreign_command && !foreign_sandbox && !missing_save_event && workspace && retired && !foreign_workspace && !missing_workspace_event && !missing_seal); // checks receipt_reconciles_rule with receipt_reconciliation_client::a_receipt_requires_every_written_part in receipt_reconciliation::a_receipt_requires_every_written_part
}

}

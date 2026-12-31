use cma_runtime::workspace_removal_pending_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_pending_removal_inventory() {
        let slots: [&[u8]; 2] = [b"first", b"second"];
        let fewer: [&[u8]; 1] = [b"first"];
        let different: [&[u8]; 2] = [b"first", b"third"];
        let accepted = pending_removal_inventory(2, &slots, &slots);
        let duplicate = pending_removal_inventory(3, &slots, &slots);
        let missing = pending_removal_inventory(2, &slots, &fewer);
        let mismatched = pending_removal_inventory(2, &slots, &different);
        assert(accepted && !duplicate && !missing && !mismatched); // checks pending_removal_inventory_rule with workspace_removal_pending_rules_client::check_pending_removal_inventory in workspace_removal_pending_rules::pending_removal_contract
    }

    pub fn check_pending_removal_receipt() {
        let admitted = pending_removal_receipt(b"op", b"op", 0, 7u8);
        let live = pending_removal_receipt(b"op", b"op", 1, 7u8);
        let foreign = pending_removal_receipt(b"op", b"other", 0, 7u8);
        assert(admitted == Ok(7u8) && live.is_err() && foreign.is_err()); // checks pending_removal_receipt_rule with workspace_removal_pending_rules_client::check_pending_removal_receipt in workspace_removal_pending_rules::pending_removal_contract
    }

    pub fn check_pending_removal_confirm() {
        let admitted = pending_removal_confirm(Some(7u8));
        let missing = pending_removal_confirm::<u8>(None);
        assert(admitted.is_ok() && admitted.unwrap() == 7u8 && missing.is_err()); // checks pending_removal_confirm_rule with workspace_removal_pending_rules_client::check_pending_removal_confirm in workspace_removal_pending_rules::pending_removal_contract
    }

    pub fn check_pending_removal_publish() {
        let ready = pending_removal_publish(0, 7u8);
        let pending = pending_removal_publish(1, 7u8);
        assert(ready == Ok(7u8) && pending.is_err()); // checks pending_removal_publish_rule with workspace_removal_pending_rules_client::check_pending_removal_publish in workspace_removal_pending_rules::pending_removal_contract
    }
}

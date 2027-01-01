use cma_core_store::sandbox_transactions::receipt_reconciliation::{
    receipt_reconciles, ReceiptReadback,
};

#[test]
fn a_receipt_requires_every_written_part() {
    for mask in 0..16 {
        let bit = |index| mask & (1 << index) != 0;
        let create = ReceiptReadback::Create {
            worktree_matches: bit(0),
            agent_matches: bit(1),
            event_stored: bit(2),
        };
        assert_eq!(receipt_reconciles(create), mask & 7 == 7);
        let sandbox = ReceiptReadback::SaveSandbox {
            repair_matches: bit(0),
            revival_matches: bit(1),
            sandbox_matches: bit(2),
            event_stored: bit(3),
        };
        assert_eq!(receipt_reconciles(sandbox), mask == 15);
        for (retirement_matches, seal_agrees) in
            [(None, true), (Some(false), false), (Some(true), true)]
        {
            let workspace = ReceiptReadback::SaveWorkspace {
                workspace_matches: bit(0),
                event_stored: bit(1),
                retirement_matches,
            };
            assert_eq!(
                receipt_reconciles(workspace),
                (mask & 3 == 3) && seal_agrees
            );
        }
    }
}

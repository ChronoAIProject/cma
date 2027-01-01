use cma_sandbox_ops::outbox_shared_values::{outbox_settlement_closed, SettlementGate};

#[test]
fn outbox_settlement_closes_only_when_both_lists_are_empty() {
    for (missing, unresolved, closed) in [
        (vec![], vec![], true),
        (vec!["missing".to_owned()], vec![], false),
        (vec![], vec!["unresolved".to_owned()], false),
        (
            vec!["missing".to_owned()],
            vec!["unresolved".to_owned()],
            false,
        ),
    ] {
        assert_eq!(
            outbox_settlement_closed(&SettlementGate {
                missing,
                unresolved
            }),
            closed
        );
    }
}

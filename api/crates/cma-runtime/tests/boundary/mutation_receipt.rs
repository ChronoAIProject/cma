use cma_runtime::admission::{Descendants, JournalStatus};
use cma_runtime::mutation_receipt::*;

#[test]
fn receipt_transition_boundaries() {
    assert_eq!(outcome_state(Outcome::Completed), 2);
    assert_eq!(outcome_state(Outcome::PreBindingRefused("busy", "held")), 3);
    assert_eq!(outcome_state(Outcome::Indeterminate("lost", "")), 4);
    assert_eq!(journal_state(JournalStatus::Started), 1);
    assert_eq!(journal_state(JournalStatus::Completed), 2);
    assert_eq!(journal_state(JournalStatus::Failed), 3);
    assert_eq!(journal_state(JournalStatus::Indeterminate), 4);
    assert!(stored_status(0, None));
    assert!(!stored_status(2, None));
    assert!(stored_status(4, Some(4)));
    assert!(!stored_status(4, Some(3)));
    assert!(retained_outcome(3, None));
    assert!(!retained_outcome(3, Some(4)));
    assert!(retained_outcome(4, Some(4)));
    assert!(started_receipt(1));
    assert!(!started_receipt(4));

    let refusal = Outcome::PreBindingRefused("busy", "held");
    let failure = Outcome::Failed("busy", "held");
    assert_eq!(finish_check(refusal, failure), ReplayCheck::Accept);
    assert_eq!(finish_check(failure, refusal), ReplayCheck::Reject);
    assert_eq!(
        finish_check(refusal, refusal),
        ReplayCheck::CompareProvenance
    );
    assert_eq!(
        finish_check(refusal, Outcome::Failed("busy", "Held")),
        ReplayCheck::Reject
    );
    assert_eq!(
        finish_check(Outcome::Completed, Outcome::Completed),
        ReplayCheck::CompareReceipt
    );
    assert_eq!(
        finish_check(Outcome::Indeterminate("busy", "held"), failure),
        ReplayCheck::Reject
    );
    use Descendants::{ActivateOnSuccess, Invalidate, Preserve};
    assert_eq!(
        completion_plan(1, 2, ActivateOnSuccess),
        Completion::RankUnblockAndEvict
    );
    assert_eq!(completion_plan(1, 2, Invalidate), Completion::RankAndEvict);
    assert_eq!(
        completion_plan(1, 3, ActivateOnSuccess),
        Completion::RankAndEvict
    );
    assert_eq!(completion_plan(1, 4, Preserve), Completion::Persist);
    assert_eq!(
        completion_plan(2, 2, ActivateOnSuccess),
        Completion::ComparePrior
    );

    assert!(fits_column(Encoded::Identity, 65_536));
    assert!(!fits_column(Encoded::Identity, 65_537));
    assert!(fits_column(Encoded::Outcome, 1_048_576));
    assert!(!fits_column(Encoded::Outcome, 1_048_577));
    assert!(failure_fields(
        &[b'a'; 128],
        "界".repeat(1024).chars().count()
    ));
    assert!(!failure_fields(&[b'a'; 129], 0));
    assert!(failure_fields(b"_a09z", 0));
    assert!(!failure_fields(b"BAD", 0));
    assert!(!failure_fields(b"a-b", 0));
    assert!(!failure_fields(b"", 0));
    assert!(!failure_fields(b"ok", 1025));
    assert!(indexed_operation_key("id", "id", 12345678, 12345678));
    assert!(!indexed_operation_key("id", "ID", 12345678, 12345678));
    assert!(!indexed_operation_key("id", "id", 12345678, 12345679));

    assert_eq!(budget_action(2, Some(false)), BudgetAction::Historical);
    assert_eq!(budget_action(3, Some(false)), BudgetAction::Reject);
    assert_eq!(budget_action(3, Some(true)), BudgetAction::Finish);
    assert_eq!(budget_action(3, None), BudgetAction::Reserve);
    assert!(!debit_applied(0));
    assert!(debit_applied(1));
    assert!(!debit_applied(2));
    assert_eq!(recovery_error(true, None), TicketAction::ReturnError);
    assert_eq!(recovery_error(false, None), TicketAction::Observe);
    assert_eq!(recovery_error(false, Some(true)), TicketAction::Absorb);
    assert_eq!(recovery_error(true, Some(true)), TicketAction::ReturnError);
    assert_eq!(
        recovery_error(false, Some(false)),
        TicketAction::ReturnError
    );
    assert_eq!(publish_commit(Some(17), true), Some(17));
    assert_eq!(publish_commit(Some(17), false), None);
    assert_eq!(publish_commit(None::<u8>, true), None);
}

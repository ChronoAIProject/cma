use std::{collections::BTreeSet, error::Error};

use cma_core_store::outbox_debt_storage::{DebtWriteOp, RetireDebtPlanContext, WriterError};
use mongodb::{bson::doc, error::Error as MongoError};

#[test]
fn retirement_debt_storage_keeps_exact_evidence() {
    let parent = doc! {"_id": "sandbox", "op_fence": 7i64};
    let guard = doc! {"_id": "mint", "status": "guard_pending"};
    let known = BTreeSet::from(["mint".to_owned(), "release".to_owned()]);
    let context = RetireDebtPlanContext {
        parent: Some(&parent),
        guard_row: Some(&guard),
        known_debt_ids: Some(&known),
    };
    assert!(std::ptr::eq(context.parent.unwrap(), &parent));
    assert!(std::ptr::eq(context.guard_row.unwrap(), &guard));
    assert!(std::ptr::eq(context.known_debt_ids.unwrap(), &known));
    let absent = RetireDebtPlanContext::default();
    assert_eq!(absent.parent, None);
    assert_eq!(absent.guard_row, None);
    assert_eq!(absent.known_debt_ids, None);

    let exact = DebtWriteOp::UpdateMatchedOne {
        filter: doc! {"_id": "mint", "op_fence": 7i64},
        update: doc! {"$set": {"status": "pending"}},
    };
    let DebtWriteOp::UpdateMatchedOne { filter, update } = exact else {
        panic!("expected a matched write");
    };
    assert_eq!(filter, doc! {"_id": "mint", "op_fence": 7i64});
    assert_eq!(update, doc! {"$set": {"status": "pending"}});
}

#[test]
fn outbox_writer_error_keeps_failure_text_and_driver_detail() {
    for (error, text) in [
        (
            WriterError::Invalid("lifecycle fence"),
            "outbox identity or payload is invalid: lifecycle fence",
        ),
        (WriterError::StaleFence, "outbox origin fence changed"),
        (
            WriterError::Superseded,
            "outbox origin or phase was superseded",
        ),
        (WriterError::Missing, "exact outbox row is missing"),
        (
            WriterError::DuplicateConflict,
            "outbox immutable identity conflicts with the existing row",
        ),
    ] {
        assert_eq!(error.to_string(), text);
        assert!(error.source().is_none());
    }

    #[derive(Debug, PartialEq)]
    struct OriginalDriverDetail(u64);
    let driver = MongoError::custom(OriginalDriverDetail(7));
    let text = driver.to_string();
    let error = WriterError::from(driver);
    assert_eq!(error.to_string(), text);
    let WriterError::Mongo(cause) = error else {
        panic!("expected the original driver failure");
    };
    assert_eq!(
        cause.get_custom::<OriginalDriverDetail>(),
        Some(&OriginalDriverDetail(7))
    );
}

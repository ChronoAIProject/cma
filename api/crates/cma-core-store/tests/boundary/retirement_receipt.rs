use cma_core_store::sandbox_storage::retirement_receipt::rules::{
    retirement_receipt_attempts, retirement_receipt_step, RetirementReceiptStep,
    TRANSACTION_ATTEMPTS,
};
use mongodb::bson::doc;

#[test]
fn retirement_receipt_uses_five_zero_based_attempts() {
    assert_eq!(TRANSACTION_ATTEMPTS, 5);
    assert_eq!(retirement_receipt_attempts(), [0, 1, 2, 3, 4]);
}

#[test]
fn retirement_receipt_retries_only_absence() {
    let row = doc! {"_id": "sbx-retiring", "op_fence": 41_i64};
    assert!(matches!(
        retirement_receipt_step::<_, &str>(Ok(Some(row.clone()))),
        RetirementReceiptStep::Found(found) if found == row
    ));
    assert!(matches!(
        retirement_receipt_step::<u64, _>(Err("unavailable")),
        RetirementReceiptStep::Refuse("unavailable")
    ));
    assert!(matches!(
        retirement_receipt_step::<u64, &str>(Ok(None)),
        RetirementReceiptStep::ReadAgain
    ));
}

#[tokio::test]
async fn an_unread_receipt_is_not_reported_as_absent() {
    let store = super::sandbox_records::silent_store().await;
    let read = store
        .retirement_receipt_reader(doc! { "_id": "sbx-retiring" })
        .await;
    assert!(matches!(
        read,
        Err(layer2_core::sandbox::store::SandboxStoreError::Unavailable(
            _
        ))
    ));
}

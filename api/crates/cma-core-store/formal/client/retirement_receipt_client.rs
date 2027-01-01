use cma_core_store::sandbox_storage::retirement_receipt::rules::{
    retirement_receipt_attempts, retirement_receipt_step, RetirementReceiptStep,
};
use vstd::prelude::*;

verus! {
    pub fn linked_retirement_receipt_attempts() {
        let attempts = retirement_receipt_attempts();
        assert(attempts@ == seq![0usize, 1, 2, 3, 4]); // checks retirement_receipt_attempts_rule with retirement_receipt_client::linked_retirement_receipt_attempts in retirement_receipt::retirement_receipt_uses_five_zero_based_attempts
    }

    pub fn linked_retirement_receipt_step(row: &u64, error: &u8) {
        let found = retirement_receipt_step::<&u64, &u8>(Ok(Some(row)));
        let refusal = retirement_receipt_step::<&u64, &u8>(Err(error));
        let missing = retirement_receipt_step::<&u64, &u8>(Ok(None));
        let concrete = retirement_receipt_step::<u64, u8>(Ok(Some(41)));
        let ghost exact = found == RetirementReceiptStep::Found(row)
            && refusal == RetirementReceiptStep::Refuse(error)
            && missing is ReadAgain && concrete == RetirementReceiptStep::Found(41);
        assert(exact); // checks retirement_receipt_step_rule with retirement_receipt_client::linked_retirement_receipt_step in retirement_receipt::retirement_receipt_retries_only_absence
    }
}

verus! {
    pub open spec fn retirement_receipt_attempts_rule(attempts: [usize; TRANSACTION_ATTEMPTS]) -> bool {
        &&& attempts@.len() == 5
        &&& forall|index: int| 0 <= index < attempts@.len() ==> #[trigger] attempts@[index] == index
    }

    pub open spec fn retirement_receipt_step_rule<T, E>(
        observed: Result<Option<T>, E>, step: RetirementReceiptStep<T, E>,
    ) -> bool {
        match observed {
            Ok(None) => step is ReadAgain,
            Ok(Some(row)) => step == RetirementReceiptStep::Found(row),
            Err(error) => step == RetirementReceiptStep::Refuse(error),
        }
    }
}

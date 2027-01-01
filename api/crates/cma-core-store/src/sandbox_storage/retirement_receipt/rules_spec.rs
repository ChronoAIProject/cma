verus! {
    pub open spec fn retirement_receipt_attempts_rule(attempts: [usize; TRANSACTION_ATTEMPTS]) -> bool {
        &&& attempts@.len() == 5
        &&& forall|index: int| 0 <= index < attempts@.len() ==> #[trigger] attempts@[index] == index
    }

    pub open spec fn retirement_receipt_step_rule<T, E>(
        observed: Result<Option<T>, E>, step: RetirementReceiptStep<T, E>,
    ) -> bool {
        &&& (step is ReadAgain) <==> observed == Ok(None)
        &&& (step is Found) <==> (observed matches Ok(Some(_)))
        &&& (step is Refuse) <==> observed is Err
        &&& step matches RetirementReceiptStep::Found(row) ==> observed == Ok(Some(row))
        &&& step matches RetirementReceiptStep::Refuse(error) ==> observed == Err(error)
    }
}

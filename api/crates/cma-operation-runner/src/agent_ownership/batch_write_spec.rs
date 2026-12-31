verus! {

pub open spec fn batch_write_plan_result<Leases>(
    receipt: Option<Result<RenewalBatchReceipt<Leases>, OwnershipError>>,
    result: BatchWritePlan<Leases>,
) -> bool {
    &&& (result is Apply <==> (receipt matches Some(Ok(RenewalBatchReceipt::Committed(_)))))
    &&& (result matches BatchWritePlan::Apply(leases) ==>
        receipt == Some(Ok(RenewalBatchReceipt::Committed(leases))))
    &&& (result is CheckPartialFallback <==>
        receipt == Some(Ok(RenewalBatchReceipt::PartialMatchAborted)))
    &&& (result is CheckUnconfirmedObservation <==>
        (receipt matches Some(Err(OwnershipError::Unavailable(_)))))
    &&& (result is ContainTimedOut <==> receipt is None)
    &&& (result matches BatchWritePlan::Reject(error) ==> receipt == Some(Err(error)))
}

pub open spec fn batch_receipt_count_result(
    owners: usize, received: usize, distinct: usize, result: bool,
) -> bool {
    result <==> (owners, received) == (received, distinct)
}

}

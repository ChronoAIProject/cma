verus! {

pub open spec fn activation_records_result(
    latch: Option<ActivationStateV1>,
    receipt: ActivationReceipt,
    out: ExecutionResult<Option<ActivationStateV1>>,
) -> bool {
    let agrees = match latch {
        Some(ActivationStateV1::Activated { .. }) => receipt is Matching,
        _ => receipt is Missing,
    };
    &&& (out is Ok <==> agrees)
    &&& (out is Ok ==> out->Ok_0 == latch)
    &&& (out is Err ==> out->Err_0 is Corrupt)
}

}

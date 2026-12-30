verus! {

pub open spec fn retirement_gate_result<E>(
    observed: RetirementGate<E>,
    result: Result<bool, E>,
) -> bool {
    match result {
        Ok(clear) => {
            ||| observed == RetirementGate::SealSettlement(Ok(clear))
            ||| observed == RetirementGate::PoolClaimOutstanding(Ok(!clear))
            ||| observed == RetirementGate::ArchivePending(Ok(!clear))
        }
        Err(err) => {
            ||| observed == RetirementGate::SealSettlement(Err(err))
            ||| observed == RetirementGate::PoolClaimOutstanding(Err(err))
            ||| observed == RetirementGate::ArchivePending(Err(err))
        }
    }
}

}

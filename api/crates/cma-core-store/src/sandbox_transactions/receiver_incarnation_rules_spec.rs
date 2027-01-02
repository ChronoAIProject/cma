verus! {

pub open spec fn expected_receiver_epoch_rule(
    owner_epoch: u64, expected: Result<Option<i64>, EpochOutOfRange>,
) -> bool {
    &&& expected is Err <==> owner_epoch as int > i64::MAX as int
    &&& expected matches Ok(epoch) ==> {
        &&& epoch is None <==> owner_epoch == 0
        &&& epoch is Some ==> epoch->0 as int == owner_epoch as int
    }
}

} // verus!

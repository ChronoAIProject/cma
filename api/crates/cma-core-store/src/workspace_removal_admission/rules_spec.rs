verus! {

pub open spec fn removal_predecessor_rule(current: bool, discarded: bool, source: RemovalPredecessor) -> bool {
    &&& (source is Missing <==> !(current || discarded))
    &&& (source is Current <==> current)
    &&& (source is Discarded <==> discarded && !current)
}

pub open spec fn removal_admission_rule(fence: u64, observed: Option<u64>, confirmed: bool) -> bool {
    confirmed <==> observed == Some(fence)
}

}

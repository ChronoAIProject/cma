verus! {

pub open spec fn snapshot_batch_rule(snapshot: bool, batched: bool, result: bool) -> bool {
    &&& (result ==> snapshot)
    &&& (result ==> batched)
    &&& (snapshot && batched ==> result)
}

}

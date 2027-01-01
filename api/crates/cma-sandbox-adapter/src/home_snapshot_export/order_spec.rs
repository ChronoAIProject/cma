verus! {

pub open spec fn snapshot_agent_order_rule(previous: Seq<u8>, next: Seq<u8>, ordered: bool) -> bool {
    let common = if previous.len() <= next.len() { previous.len() } else { next.len() };
    ordered == (
        (exists |i: int| 0 <= i < common && #[trigger] previous[i] < next[i]
            && forall |j: int| 0 <= j < i ==> #[trigger] previous[j] == next[j])
        || (previous.len() < next.len()
            && forall |j: int| 0 <= j < common ==> #[trigger] previous[j] == next[j])
    )
}

}

verus! {

pub open spec fn legacy_selected_pool_rule(
    lanes: Seq<(bool, Option<&str>)>, machine: bool, result: Option<&str>,
) -> bool {
    &&& ((forall |i: int| 0 <= i < lanes.len() ==> (#[trigger] lanes[i]).0 != machine) ==> result.is_none())
    &&& forall |i: int| 0 <= i < lanes.len() && (#[trigger] lanes[i]).0 == machine
        && (forall |prior: int| 0 <= prior < i ==> (#[trigger] lanes[prior]).0 != machine)
        ==> result == lanes[i].1
}

pub open spec fn legacy_drain_rule(
    replicas: u32, image: &str, selected: Option<(u32, &str)>, result: bool,
) -> bool {
    !result <==> replicas > 0 && (
        selected is None || (selected->Some_0.0 == 0 && selected->Some_0.1@ == image@)
    )
}

}

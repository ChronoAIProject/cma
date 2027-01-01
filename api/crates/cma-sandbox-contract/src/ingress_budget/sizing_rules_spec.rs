verus! {

pub open spec fn initial_ingress_floors_rule(total: usize, control: usize, transformation: usize, metadata: usize, result: bool) -> bool {
    result <==> (
        control > 0 && transformation > 0
        && (control as int + transformation as int + metadata as int) < total as int
        && total as int <= u32::MAX as int
    )
}

pub open spec fn ingress_process_floor_rule(total: usize, control: usize, transformation: usize, metadata: usize, additional: usize, result: Option<usize>) -> bool {
    let retained = metadata as int + additional as int;
    if (retained + control as int + transformation as int) < total as int {
        result matches Some(bytes) && bytes as int == retained
    } else {
        result is None
    }
}

}

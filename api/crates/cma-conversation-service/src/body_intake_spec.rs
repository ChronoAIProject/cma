verus! {

pub open spec fn reusable_charge_rule(held: usize, maximum: usize, result: bool) -> bool {
    result <==> !(maximum < held)
}

pub open spec fn body_reservation_rule(hint: Option<u64>, maximum: usize, result: u32) -> bool {
    let exact = match hint { Some(value) => value as int, None => maximum as int };
    let bounded = if exact > maximum { maximum as int } else { exact };
    result == bounded as u32
}

pub open spec fn retained_charge_rule(reserved: usize, observed: usize, result: Option<usize>) -> bool {
    (result is None <==> reserved < observed)
        && (result is Some ==> result->Some_0 == observed)
}
}

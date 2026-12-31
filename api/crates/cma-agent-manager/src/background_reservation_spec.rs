verus! {

pub open spec fn reservation_rule(
    total: usize, reserved: usize, requested: usize, plan: Option<(u32, usize)>,
) -> bool {
    let occupied = reserved as int + requested as int;
    let fits = 1 <= requested && requested as int <= u32::MAX as int && occupied < total as int;
    match plan {
        Some((permit_count, next_reserved)) => fits && permit_count as int == requested as int
            && next_reserved as int == occupied,
        None => !fits,
    }
}

pub open spec fn reservation_release_rule(reserved: usize, released: usize, remaining: Option<usize>) -> bool {
    match remaining {
        None => released > reserved,
        Some(count) => count as int + released as int == reserved as int,
    }
}

}

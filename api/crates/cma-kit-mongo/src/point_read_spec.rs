verus! {

pub open spec fn byte_total_rule(
    used: usize, added: usize, limit: usize, total: Option<usize>,
) -> bool {
    let bytes = used as int + added as int;
    match total {
        Some(n) => n as int == bytes && bytes <= limit as int,
        None => bytes > limit as int,
    }
}

} // verus!

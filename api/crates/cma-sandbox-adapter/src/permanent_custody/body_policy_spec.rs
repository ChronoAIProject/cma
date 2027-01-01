verus! {

pub open spec fn custody_body_declaration_rule(
    declared: Option<u64>,
    limit: u64,
    allowed: bool,
) -> bool {
    !allowed == (declared.is_some() && declared->Some_0 > limit)
}

pub open spec fn custody_body_chunk_rule(
    retained: usize,
    incoming: usize,
    limit: usize,
    allowed: bool,
) -> bool {
    allowed == (limit == usize::MAX || retained as int + incoming as int <= limit as int)
}

}

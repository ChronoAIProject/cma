verus! {

pub open spec fn recovery_lineage_page_rule(rows: usize, limit: usize, page: LineagePage) -> bool {
    match page {
        LineagePage::Complete => rows < limit,
        LineagePage::Continue => rows == limit,
        LineagePage::Oversized => rows > limit,
    }
}

pub open spec fn recovery_lineage_budget_rule(
    count: usize, bytes: usize, size: usize, max_children: usize, max_bytes: usize,
    next: Option<(usize, usize)>,
) -> bool {
    let total = bytes as int + size as int;
    match next {
        Some((new_count, new_bytes)) =>
            count < max_children && total <= max_bytes
                && new_count as int == count as int + 1 && new_bytes as int == total,
        None => count >= max_children || total > max_bytes,
    }
}

}

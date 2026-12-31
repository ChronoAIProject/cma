verus! {
    pub open spec fn source_point_page_rule(turn: u64, through: u64, after: u64, limit: u16, maximum: usize, result: PointPage) -> bool {
        let legal = 0 < limit as int <= maximum as int && turn as int <= after as int + 1 && after <= through;
        match result {
            PointPage::Invalid => !legal,
            PointPage::Exhausted => legal && after == through,
            PointPage::Read { first, last } => legal && after < through
                && first as int == after as int + 1 && first <= last
                && last <= through && last as int <= after as int + limit as int
                && (last == through || last as int == after as int + limit as int),
        }
    }
}

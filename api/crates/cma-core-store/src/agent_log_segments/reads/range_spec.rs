verus! {

pub open spec fn segment_page_rule(
    after: u64, through: u64, limit: u16, captured: i64, maximum: i64, result: SegmentPage,
) -> bool {
    let signed = after <= i64::MAX as u64 && through <= i64::MAX as u64;
    let in_range = after <= through && through as int <= captured && through as int <= maximum;
    match result {
        SegmentPage::Overflow => !signed,
        SegmentPage::Conflict => signed && !in_range,
        SegmentPage::Read { after: start, end } => {
            &&& signed && in_range
            &&& start as int == after as int
            &&& after as int <= end as int <= through as int
            &&& end as int - after as int <= limit as int
            &&& (end as int == through as int || end as int - after as int == limit as int)
        }
    }
}

}

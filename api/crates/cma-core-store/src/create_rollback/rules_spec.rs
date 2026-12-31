verus! {
    pub open spec fn compact_home_receipt_rule(compact: &str, attachment: &str, matches: bool) -> bool {
        matches <==> compact@ == attachment@
    }
}

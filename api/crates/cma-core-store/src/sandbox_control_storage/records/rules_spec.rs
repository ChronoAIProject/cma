verus! {
    pub open spec fn control_index_agrees_rule(
        key: &str, observed: IndexValue<'_>, expected: IndexValue<'_>, agrees: bool,
    ) -> bool {
        agrees == (
            key@ == "record"@
            || (observed matches IndexValue::Text(text)
                && expected matches IndexValue::Text(wanted) && text@ == wanted@)
            || (observed matches IndexValue::Signed(number)
                && expected == IndexValue::Signed(number))
            || (observed matches IndexValue::Flag(flag)
                && expected == IndexValue::Flag(flag))
        )
    }
}

verus! {
    pub open spec fn unchecked_reconciliation_park_rule(
        reason: &str,
        parked: Option<bool>,
        checked: Option<bool>,
        recheck: Option<&str>,
        eligible: bool,
    ) -> bool {
        eligible <==> parked == Some(true) && (checked != Some(true)
            || match recheck { Some(stored) => stored@ != reason@, None => true })
    }
}

verus! {

pub open spec fn recorded_effect_confirmed_rule(found: Option<bool>, confirmed: bool) -> bool {
    confirmed == (found == Some(true))
}

pub open spec fn segmented_change_rule(format: Option<bool>, route: SegmentedChangeRoute) -> bool {
    &&& (route is Missing) == (format is None)
    &&& (route is Publish) == (format == Some(true))
}

} // verus!

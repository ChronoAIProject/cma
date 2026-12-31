verus! {

pub open spec fn home_view_source_check_rule(
    prior: Option<&str>, observed: Option<&str>, check: HomeViewSourceCheck,
) -> bool {
    if prior is None {
        check is ConfirmSource
    } else if observed is Some && prior->Some_0@ == observed->Some_0@ {
        check is SameBinding
    } else {
        check is ChangedBinding
    }
}

}

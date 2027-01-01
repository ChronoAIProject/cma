verus! {

pub open spec fn optional_text(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        Some(text) => Some(text@),
        None => None,
    }
}

pub open spec fn runtime_snapshot(value: Option<EnvironmentRuntime<'_>>) -> Option<(
    Option<Seq<char>>, Seq<char>, Seq<char>, Option<u64>, Seq<char>,
)> {
    match value {
        Some(value) => Some((optional_text(value.boot), value.runtime@, value.version@, value.generation, value.bound_at@)),
        None => None,
    }
}

pub open spec fn environment_runtime_matches_rule(
    left: Option<EnvironmentRuntime<'_>>, right: Option<EnvironmentRuntime<'_>>, equal: bool,
) -> bool {
    equal <==> runtime_snapshot(left) == runtime_snapshot(right)
}

pub open spec fn agent_snapshot(value: Option<(&str, &str)>) -> Option<(Seq<char>, Seq<char>)> {
    match value {
        Some((id, created)) => Some((id@, created@)),
        None => None,
    }
}

#[verifier::prophetic]
pub open spec fn exact_record_comparison<'a, Record, Compare: FnOnce(&'a Record, &'a Record) -> bool>(
    compare: Compare, left: &'a Record, right: &'a Record,
) -> bool {
    &&& compare.requires((left, right))
    &&& compare.ensures((left, right), *left == *right)
    &&& !compare.ensures((left, right), *left != *right)
}

#[verifier::prophetic]
pub open spec fn environment_release_comparisons<'a, Home, Credential, H, C>(
    left: &EnvironmentReleaseValues<'a, Home, Credential>,
    right: &EnvironmentReleaseValues<'a, Home, Credential>,
    home: H,
    credential: C,
) -> bool
    where H: FnOnce(&'a Home, &'a Home) -> bool, C: FnOnce(&'a Credential, &'a Credential) -> bool,
{
    let runtime_matches = runtime_snapshot(left.runtime) == runtime_snapshot(right.runtime);
    &&& (runtime_matches ==> exact_record_comparison(home, left.home, right.home))
    &&& (runtime_matches && *left.home == *right.home && left.status == right.status
        ==> exact_record_comparison(credential, left.credential, right.credential))
}

pub open spec fn environment_release_matches_rule<Home, Credential>(
    left: &EnvironmentReleaseValues<'_, Home, Credential>,
    right: &EnvironmentReleaseValues<'_, Home, Credential>,
    equal: bool,
) -> bool {
    equal <==> runtime_snapshot(left.runtime) == runtime_snapshot(right.runtime)
        && *left.home == *right.home
        && left.status == right.status
        && *left.credential == *right.credential
        && agent_snapshot(left.agent) == agent_snapshot(right.agent)
}

}

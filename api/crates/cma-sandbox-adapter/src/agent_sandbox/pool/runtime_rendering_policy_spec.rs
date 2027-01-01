use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn retained_runtime_reserved_key(key: &str, annotation: &str) -> bool {
    let bytes = key.spec_bytes();
    let prefix = "cma/native-".spec_bytes();
    key@ == annotation@ || prefix.len() <= bytes.len()
        && (forall|i: int| 0 <= i < prefix.len() ==> #[trigger] bytes[i] == prefix[i])
}

pub open spec fn retained_runtime_reserved_metadata_rule(
    keys: Seq<&str>, annotation: &str, found: bool,
) -> bool {
    found <==> exists|i: int| 0 <= i < keys.len()
        && retained_runtime_reserved_key(#[trigger] keys[i], annotation)
}

pub open spec fn retained_runtime_name_rule(
    recorded: Option<&str>, requested: &str, result: bool,
) -> bool {
    result <==> match recorded {
        Some(name) => name@ == requested@,
        None => false,
    }
}

pub open spec fn resumed_runtime_generation_rule(
    native_vct: bool, recorded: u64, requested: u64, result: bool,
) -> bool {
    result <==> native_vct && 1 < requested && recorded < requested
}

pub open spec fn retained_runtime_mount_count_rule(
    observed: usize, expected: usize, result: bool,
) -> bool {
    result <==> observed == expected
}

pub open spec fn retained_runtime_mount_rule(
    observed: (&str, &str, Option<&str>, bool, &str),
    expected: (&str, &str, &str, &str),
    result: bool,
) -> bool {
    result <==> observed.0@ == expected.0@
        && observed.1@ == expected.1@
        && match observed.2 { Some(sub_path) => sub_path@ == expected.2@, None => false }
        && !observed.3
        && observed.4@ == expected.3@
}

pub open spec fn retained_runtime_mount_set_rule(
    count: bool, home: bool, state: bool, transfer: bool, result: bool,
) -> bool {
    result <==> (count && (home && state && transfer))
}

pub open spec fn retained_runtime_value_matches(observed: Option<&str>, expected: &str) -> bool {
    match observed {
        Some(value) => value@ == expected@,
        None => false,
    }
}

pub open spec fn retained_runtime_identity_rule(
    observed: (&str, &str, &str, u64, Option<&str>),
    retained: (&str, &str, &str, u64, &str),
    result: bool,
) -> bool {
    result <==> observed.0@ == retained.0@
        && observed.1@ == retained.1@
        && observed.2@ == retained.2@
        && retained.3 <= observed.3
        && retained_runtime_value_matches(observed.4, retained.4)
}

pub open spec fn retained_runtime_launch_rule(
    observed: (&str, Option<&str>, usize, Option<u64>, bool, bool),
    expected: (&str, &str),
    result: bool,
) -> bool {
    result <==> observed.0@ == expected.0@
        && retained_runtime_value_matches(observed.1, expected.1)
        && observed.2 == 1
        && observed.3 is None
        && observed.4
        && !observed.5
}

pub open spec fn retained_runtime_environment_rule(
    observed: (Option<&str>, Option<&str>, Option<&str>),
    expected: (&str, &str, &str),
    has_token: bool,
    result: bool,
) -> bool {
    result <==> !has_token
        && retained_runtime_value_matches(observed.0, expected.0)
        && retained_runtime_value_matches(observed.1, expected.1)
        && retained_runtime_value_matches(observed.2, expected.2)
}

pub open spec fn retained_runtime_environment_home_rule(
    observed: (Option<&str>, Option<&str>, Option<&str>),
    expected: (&str, &str),
    result: bool,
) -> bool {
    result <==> retained_runtime_value_matches(observed.0, expected.0)
        && retained_runtime_value_matches(observed.1, expected.1)
        && retained_runtime_value_matches(observed.2, expected.1)
}

}

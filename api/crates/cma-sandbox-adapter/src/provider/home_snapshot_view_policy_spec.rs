verus! {

pub open spec fn home_view_name_prefix_rule(digest: Seq<u8>, prefix: Option<&[u8]>) -> bool {
    if digest.len() < 52 {
        prefix is None
    } else {
        match prefix {
            Some(bytes) => bytes@ == digest.subrange(0, 52),
            None => false,
        }
    }
}

pub open spec fn distinct_home_view_name_rule(name: &str, source: &str, distinct: bool) -> bool {
    distinct == (name@ != source@)
}

pub open spec fn home_view_binding_rule(
    deleting: bool, phase: Option<&str>, volume: Option<&str>, result: HomeViewBinding,
) -> bool {
    if deleting {
        result is Releasing
    } else if phase is None || phase->Some_0@ == "Pending"@ {
        result is Pending
    } else if phase->Some_0@ == "Bound"@ && volume is Some {
        match result {
            HomeViewBinding::Bound(name) => name@ == volume->Some_0@,
            _ => false,
        }
    } else {
        result is Conflict
    }
}

// Exact Unicode White_Space from the Rust char classifier.
pub open spec fn whitespace(ch: char) -> bool {
    let cp = ch as u32;
    ch == ' ' || 9 <= cp <= 13 || cp == 0x85 || cp == 0xa0 || cp == 0x1680
        || 0x2000 <= cp <= 0x200a || cp == 0x2028 || cp == 0x2029
        || cp == 0x202f || cp == 0x205f || cp == 0x3000
}

pub open spec fn home_view_control_scalar(value: char) -> bool {
    let cp = value as u32;
    cp <= 0x1f || 0x7f <= cp <= 0x9f
}

pub open spec fn home_view_volume_name_rule(value: Seq<char>, valid: bool) -> bool {
    valid == (value.len() > 0 && !whitespace(value[0]) && !whitespace(value[value.len() - 1])
        && forall |i: int| 0 <= i < value.len() ==> !home_view_control_scalar(#[trigger] value[i]))
}

pub open spec fn home_view_optional_text(expected: Option<&str>, observed: Option<&str>) -> bool {
    match (expected, observed) {
        (Some(expected), Some(observed)) => expected@ == observed@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn home_view_metadata_rule(expected: HomeViewMetadata, observed: HomeViewMetadata, matches: bool) -> bool {
    matches == (home_view_optional_text(expected.namespace, observed.namespace)
        && home_view_optional_text(expected.name, observed.name)
        && home_view_optional_text(expected.controller, observed.controller)
        && observed.owner_count == 0)
}

pub open spec fn home_view_annotation_rule(expected: Option<&str>, observed: Option<&str>, matches: bool) -> bool {
    matches == home_view_optional_text(expected, observed)
}

pub open spec fn home_view_policy_rule(
    mode: Option<&str>, selector_present: bool, attributes: Option<&str>, namespace: Option<&str>,
    expected: Option<HomeViewReference>, observed: Option<HomeViewReference>, matches: bool,
) -> bool {
    let correct_source = match (expected, observed) {
        (_, None) => true,
        (Some(required), Some(actual)) => home_view_optional_text(required.group, actual.group)
            && required.kind@ == actual.kind@ && required.name@ == actual.name@
            && (actual.namespace is None || home_view_optional_text(namespace, actual.namespace)),
        _ => false,
    };
    matches == ((mode is None || mode->Some_0@ == "Filesystem"@)
        && !selector_present && attributes is None && correct_source)
}

}

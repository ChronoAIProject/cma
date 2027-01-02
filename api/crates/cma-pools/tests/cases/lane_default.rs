use cma_pools::lane_default::{first_image, retarget_keeps_operator, retarget_request_valid};

#[test]
fn a_new_lane_starts_only_with_a_named_image() {
    for (image, expected) in [
        (
            Some("example.invalid/agent:v1"),
            Some("example.invalid/agent:v1"),
        ),
        (
            Some(" example.invalid/agent:v1 "),
            Some(" example.invalid/agent:v1 "),
        ),
        (Some("  \t"), None),
        (Some("\u{2003}\u{a0}"), None),
        (Some("\u{2003}é\u{a0}"), Some("\u{2003}é\u{a0}")),
        (Some(""), None),
        (None, None),
    ] {
        assert_eq!(first_image(image), expected);
    }
}

#[test]
fn a_new_size_needs_a_pool_and_stays_within_the_limit() {
    for (pool, replicas, valid) in [
        ("pool", 0, true),
        ("pool", 1000, true),
        ("pool", 1001, false),
        ("pool", u32::MAX, false),
        ("", 0, false),
        ("", 1001, false),
    ] {
        assert_eq!(
            retarget_request_valid(pool, replicas),
            valid,
            "{pool} {replicas}"
        );
    }
}

#[test]
fn the_size_of_an_operator_stays() {
    for (operator, replicas, allowed) in [
        (None, 0, true),
        (None, 7, true),
        (Some(0), 0, true),
        (Some(7), 7, true),
        (Some(7), 6, false),
        (Some(7), 8, false),
        (Some(0), 7, false),
    ] {
        assert_eq!(
            retarget_keeps_operator(operator, replicas),
            allowed,
            "{operator:?} {replicas}"
        );
    }
}

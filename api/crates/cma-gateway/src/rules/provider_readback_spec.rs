use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn relay_source_rule(kind: &str, issuer: &str, expected: &str, platform: &str, matches: bool) -> bool {
    matches == (kind@ == "nyxid_relay"@ && issuer@ == expected@
        && set!["telegram"@, "telegram-new"@].contains(platform@))
}

pub open spec fn agent_hash_tag_rule(hash: &str, end: Option<usize>) -> bool {
    let accepted = super::provider_keys::key_prefix_at(
        hash.spec_bytes(), 0, seq![115u8, 104u8, 97u8, 50u8, 53u8, 54u8, 58u8]);
    if accepted { end == Some(7usize) } else { end is None }
}

pub open spec fn observed_expiry_rule(fraction: Option<&str>, observed: Option<i64>, requested: Option<i64>, matches: bool) -> bool {
    let exact_time = observed is Some && observed == requested;
    let exact_fraction = match fraction {
        Some(suffix) => super::transport::expires_at_fraction_rule(suffix.spec_bytes(), true),
        None => true
    };
    matches == (exact_time && exact_fraction)
}

pub open spec fn channel_credentials_rule(
    agent: Option<&str>, route: Option<&str>, observed_agent: &str, observed_route: &str, matches: bool,
) -> bool {
    let retained_route = super::audit::field_text(route);
    let route_matches = retained_route == Some(observed_route@)
        || (retained_route is None && observed_route@.len() == 0);
    matches == (super::audit::field_text(agent) == Some(observed_agent@) && route_matches)
}

pub open spec fn rotation_readback_rule(
    replacement: (Option<&str>, Option<&str>),
    retained: (Option<&str>, Option<&str>),
    observed_agent: &str,
    observed_route: &str,
    result: RotationReadback,
) -> bool {
    let replacement_matches = channel_credentials_rule(
        replacement.0, replacement.1, observed_agent, observed_route, true,
    );
    let retained_matches = channel_credentials_rule(
        retained.0, retained.1, observed_agent, observed_route, true,
    );
    ((result is FinishReplacement) == replacement_matches)
        && ((result is Foreign) == (!replacement_matches && !retained_matches))
}

}

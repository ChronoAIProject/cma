//! Decisions on HTTP observations for embedded Trigger buttons.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("trigger_button_rules_spec.rs");

/// Keep the original field only when exactly one Referer decodes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures button_referrer_header_rule(first, repeated, result)))]
pub fn button_referrer_header(first: Option<&str>, repeated: bool) -> Option<&str> {
    if repeated {
        None
    } else {
        first
    }
}

/// Accept the literal host characters permitted by the existing CSP interpolation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures button_csp_host_rule(host@, result)))]
pub fn button_csp_host(host: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= host.len(),
            forall|i: int| 0 <= i < index ==> button_host_byte(#[trigger] host@[i]),
        decreases host.len() - index,
    ))]
    while index < host.len() {
        let byte = host[index];
        if !((b'0' <= byte && byte <= b'9')
            || (b'A' <= byte && byte <= b'Z')
            || (b'a' <= byte && byte <= b'z')
            || byte == b'.'
            || byte == b'-')
        {
            return false;
        }
        index += 1;
    }
    true
}

/// Validate the actual parser outputs used to form a CSP origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures button_https_origin_rule(scheme, username, password, host, result)))]
pub fn button_https_origin(
    scheme: &str,
    username: &str,
    password: Option<&str>,
    host: Option<&[u8]>,
) -> bool {
    let Some(host) = host else {
        return false;
    };
    scheme == "https" && username.is_empty() && password.is_none() && button_csp_host(host)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReferrerPlan {
    AcceptOrigin,
    CheckOptions(usize),
    Refuse,
}

/// Return either the first query marker or the end of the input.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures button_query_offset_rule(value@, result)))]
pub fn button_query_offset(value: &[u8]) -> usize {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] value@[i] != b'?',
        decreases value.len() - index,
    ))]
    while index < value.len() {
        if value[index] == b'?' {
            return index;
        }
        index += 1;
    }
    index
}

/// Consume an exact path prefix and return the original unmatched suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures button_path_prefix_rule(value@, prefix@, result)))]
pub fn button_path_prefix<'a>(value: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    if prefix.len() > value.len() || !crate::entity_tag_equal(&value[..prefix.len()], prefix) {
        None
    } else {
        Some(&value[prefix.len()..])
    }
}

/// Match a button path using the actual origin, public Trigger ID and placement ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures button_path_rule(path@, origin@, trigger@, placement@, result)))]
pub fn button_path(path: &[u8], origin: &[u8], trigger: &[u8], placement: &[u8]) -> bool {
    let public_segment: &[u8] = b"api/v1/triggers/public/";
    let button_segment: &[u8] = b"/button/";

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost original = path@;
        let ghost button_suffix = button_segment@ + placement@;
        let ghost trigger_suffix = trigger@ + button_suffix;
        let ghost public_suffix = public_segment@ + trigger_suffix;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn button_split_concat(prefix: Seq<u8>, suffix: Seq<u8>)
            ensures
                (prefix + suffix).take(prefix.len() as int) == prefix,
                (prefix + suffix).skip(prefix.len() as int) == suffix,
        {
            vstd::assert_seqs_equal!((prefix + suffix).take(prefix.len() as int) == prefix);
            vstd::assert_seqs_equal!((prefix + suffix).skip(prefix.len() as int) == suffix);
        }


        assert(button_expected_path(origin@, trigger@, placement@) == origin@ + public_suffix);
        button_split_concat(origin@, public_suffix);
        button_split_concat(public_segment@, trigger_suffix);
        button_split_concat(trigger@, button_suffix);
        button_split_concat(button_segment@, placement@);
    }
    let Some(after_origin) = button_path_prefix(path, origin) else {
        return false;
    };
    let Some(after_public) = button_path_prefix(after_origin, public_segment) else {
        return false;
    };
    let Some(after_trigger) = button_path_prefix(after_public, trigger) else {
        return false;
    };
    let Some(after_button) = button_path_prefix(after_trigger, button_segment) else {
        return false;
    };
    let matching = crate::entity_tag_equal(after_button, placement);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if matching {
            vstd::assert_seqs_equal!(after_trigger@ == button_segment@ + after_button@);
            vstd::assert_seqs_equal!(after_public@ == trigger@ + after_trigger@);
            vstd::assert_seqs_equal!(after_origin@ == public_segment@ + after_public@);
            vstd::assert_seqs_equal!(original == origin@ + after_origin@);
        }
    }
    matching
}

/// Select literal-origin acceptance, the exact button path's query, or refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures button_referrer_plan_rule(
    value@, origin@, trigger@, placement@, result,
)))]
pub fn button_referrer_plan(
    value: &[u8],
    origin: &[u8],
    trigger: &[u8],
    placement: &[u8],
) -> ReferrerPlan {
    if crate::entity_tag_equal(value, origin) {
        return ReferrerPlan::AcceptOrigin;
    }
    let query = button_query_offset(value);
    if !button_path(&value[..query], origin, trigger, placement) {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn button_query_offset_is_unique(value: Seq<u8>, first: usize, second: usize)
                requires
                    button_query_offset_rule(value, first),
                    button_query_offset_rule(value, second),
                ensures
                    first == second,
            {
                if first < second {
                    assert(value[first as int] == b'?');
                    assert(value[first as int] != b'?');
                } else if second < first {
                    assert(value[second as int] == b'?');
                    assert(value[second as int] != b'?');
                }
            }


            let path = button_expected_path(origin@, trigger@, placement@);
            let end = path.len() as int;
            if button_path_has_exact_identity(value@, path, end) {
                assert(0 <= end <= usize::MAX);
                button_query_offset_is_unique(value@, query, end as usize);
                vstd::assert_seqs_equal!(value@.take(query as int) == value@.take(end));
                assert(false);
            }
        }
        return ReferrerPlan::Refuse;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let path = button_expected_path(origin@, trigger@, placement@);
        assert(path.len() == query);
        assert(button_path_has_exact_identity(value@, path, query as int));
    }
    let options = if query < value.len() {
        query + 1
    } else {
        query
    };
    ReferrerPlan::CheckOptions(options)
}

/// Choose the established language and label pair from the decoded query options.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures button_text_rule(language, label, result)))]
pub fn button_text(
    language: Option<&str>,
    label: Option<&str>,
) -> Option<(&'static str, &'static str)> {
    let english = match language {
        None => true,
        Some(lang) if lang == "en" => true,
        Some(lang) if lang == "zh" => false,
        _ => return None,
    };
    let open = match label {
        None => true,
        Some(name) if name == "open" => true,
        Some(name) if name == "try" => false,
        _ => return None,
    };
    match (english, open) {
        (true, true) => Some(("en", "Open in CMA")),
        (true, false) => Some(("en", "Try with CMA")),
        (false, true) => Some(("zh", "在 CMA 中打开")),
        (false, false) => Some(("zh", "试用 CMA")),
    }
}

/// The first raw header field and whether another field with the same name exists.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HeaderObservation<'a> {
    pub first: Option<&'a [u8]>,
    pub repeated: bool,
}

/// Select the placement only for the registered parent and an optional matching Origin field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures registered_button_parent_rule(
    registered, parent, origin, result,
)))]
pub fn registered_button_parent(
    registered: Option<&str>,
    parent: &str,
    origin: HeaderObservation<'_>,
) -> bool {
    let Some(registered) = registered else {
        return false;
    };
    registered == parent
        && (origin.first.is_none()
            || crate::single_header(origin.first, origin.repeated, parent.as_bytes()))
}

/// Require exactly one site and content type, and check activation only when present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures button_post_headers_rule(
    site, content, activation, result,
)))]
pub fn button_post_headers(
    site: HeaderObservation<'_>,
    content: HeaderObservation<'_>,
    activation: HeaderObservation<'_>,
) -> bool {
    crate::single_header(site.first, site.repeated, b"same-origin")
        && crate::single_header(
            content.first,
            content.repeated,
            b"application/x-www-form-urlencoded",
        )
        && (activation.first.is_none()
            || crate::single_header(activation.first, activation.repeated, b"?1"))
}

/// Observations used for the existing navigate/destination gate.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NavigationHeaders<'a> {
    pub mode: HeaderObservation<'a>,
    pub destination: HeaderObservation<'a>,
    pub purpose: bool,
    pub speculative: bool,
}

/// Permit a navigation to the supplied destination when no speculative field is present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_navigation_headers_rule(
    headers, destination@, result,
)))]
pub fn trigger_navigation_headers(headers: NavigationHeaders<'_>, destination: &[u8]) -> bool {
    crate::single_header(headers.mode.first, headers.mode.repeated, b"navigate")
        && crate::single_header(
            headers.destination.first,
            headers.destination.repeated,
            destination,
        )
        && !headers.purpose
        && !headers.speculative
}

/// Direct document navigation needs a unique, true user-activation field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_entry_user_navigation_rule(
    user, headers, result,
)))]
pub fn trigger_entry_user_navigation(
    user: HeaderObservation<'_>,
    headers: NavigationHeaders<'_>,
) -> bool {
    crate::single_header(user.first, user.repeated, b"?1")
        && trigger_navigation_headers(headers, b"document")
}

/// Only a successful read of a non-erasing owner permits placement lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_owner_standing_rule(standing, result)))]
pub fn trigger_owner_standing<E>(standing: Result<bool, E>) -> bool {
    matches!(standing, Ok(false))
}

/// Require the exact configured Origin and preserve the entry route's first-site semantics.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_consume_origin_rule(
    header, expected@, site, result,
)))]
pub fn trigger_consume_origin(
    header: HeaderObservation<'_>,
    expected: &[u8],
    site: Option<&[u8]>,
) -> bool {
    crate::entry_origin(
        crate::single_header(header.first, header.repeated, expected),
        site,
    )
}

/// Find the first ordered cookie with the exact target name.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires cookie_observation_laws(&entries),
        vstd::std_specs::iter::IteratorSpec::decrease(&entries) is Some,
    ensures first_entry_cookie_rule(cookie_observations(&entries), expected@, result),
))]
pub fn first_entry_cookie<'a, I>(entries: I, expected: &str) -> Option<&'a str>
where
    I: Iterator<Item = (&'a str, &'a str)>,
{
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost original = cookie_observations(&entries);
        let ghost mut index: int = 0;
    }
    let mut remaining = entries;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            original == cookie_observations(&entries),
            cookie_observation_laws(&remaining),
            vstd::std_specs::iter::IteratorSpec::decrease(&remaining) is Some,
            0 <= index <= original.len(),
            cookie_observations(&remaining) == original.skip(index),
            forall|i: int| 0 <= i < index ==> (#[trigger] original[i]).0@ != expected@,
        decreases vstd::std_specs::iter::IteratorSpec::decrease(&remaining).unwrap(),
    ))]
    loop {
        let Some((name, value)) = remaining.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(index == original.len());
            }
            return None;
        };
        if name == expected {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(cookie_at_first_match(original, expected@, index));
                assert(exists|i: int| #[trigger] cookie_at_first_match(original, expected@, i)
                    && original[i].1 == value);
            }
            return Some(value);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            vstd::assert_seqs_equal!(cookie_observations(&remaining) == original.skip(index + 1));
            index = index + 1;
        }
    }
}

/// Retain the observed placement only when there is no retirement record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    trigger_placement_rule(retired_at, result)
))]
pub fn trigger_placement<T>(retired_at: Option<T>) -> bool {
    retired_at.is_none()
}

/// Availability as observed from the Trigger store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerAvailabilityObservation {
    Draft,
    Published,
    Retired,
}

/// Only the published Trigger is visible to unauthenticated navigation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_published_rule(availability, result)))]
pub fn trigger_published(availability: TriggerAvailabilityObservation) -> bool {
    matches!(availability, TriggerAvailabilityObservation::Published)
}

/// Derive the entry-cookie attributes from the actual scheme and retained value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_cookie_attributes_rule(scheme, value, result)))]
pub fn trigger_cookie_attributes(scheme: &str, value: &str) -> (&'static str, &'static str, u64) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("__Host-");
        reveal_strlit("; Secure");
        reveal_strlit("");
    }
    crate::entry_cookie_attributes(scheme == "https", !value.is_empty())
}

/// Apply the shared Trigger and placement namespaces to the original route text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_navigation_ids_rule(public_id, placement_id, result)))]
pub fn trigger_navigation_ids(public_id: &str, placement_id: &str) -> bool {
    crate::entry_ids(public_id.as_bytes(), placement_id.as_bytes())
}

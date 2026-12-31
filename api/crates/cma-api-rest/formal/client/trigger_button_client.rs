use cma_api_rest::trigger_button_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_button_referrer_header(field: &str) {
    let repeated = button_referrer_header(Some(field), true);
    assert(repeated.is_none()); // checks button_referrer_header_rule with trigger_button_client::check_button_referrer_header in trigger_assets::button::repeated_or_unreadable_button_referrer_never_issues_intent
    let single = button_referrer_header(Some(field), false);
    assert(single == Some(field));
    let absent = button_referrer_header(None, false);
    assert(absent.is_none());
}

pub fn check_button_csp_host() {
    let safe = button_csp_host(&[b'x']);
    let wildcard = button_csp_host(&[b'*']);
    assert(!wildcard); // checks button_csp_host_rule with trigger_button_client::check_button_csp_host in trigger_assets::button::button_origin_accepts_only_literal_https_hosts
    assert(safe);
}

pub fn check_button_https_origin() {
    proof {
        reveal_strlit("");
        reveal_strlit("https");
        reveal_strlit("http");
    }
    let host: &[u8] = &[b'x'];
    let valid = button_https_origin("https", "", None, Some(host));
    let credential = button_https_origin("https", "", Some(""), Some(host));
    assert(!credential); // checks button_https_origin_rule with trigger_button_client::check_button_https_origin in trigger_assets::button::button_origin_accepts_only_literal_https_hosts
    let cleartext = button_https_origin("http", "", None, Some(host));
    let missing = button_https_origin("https", "", None, None);
    assert(valid && !cleartext && !missing);
}

pub fn check_button_query_offset() {
    let query = button_query_offset(&[b'a', b'?', b'?']);
    assert(query == 1); // checks button_query_offset_rule with trigger_button_client::check_button_query_offset in trigger_assets::button::button_referrer_binds_exact_trigger_and_placement_before_decoding_options
    let no_query = button_query_offset(&[b'x']);
    assert(no_query == 1);
}

pub fn check_button_path_prefix(value: &[u8], prefix: &[u8]) {
    let suffix = button_path_prefix(value, prefix);
    assert(suffix.is_some() ==> suffix.unwrap()@ == value@.skip(prefix@.len() as int)); // checks button_path_prefix_rule with trigger_button_client::check_button_path_prefix in trigger_assets::button::button_referrer_binds_exact_trigger_and_placement_before_decoding_options
    let missing = button_path_prefix(&[b'a', b'b'], &[b'c']);
    assert(missing.is_none());
}

pub fn check_button_path(path: &[u8], origin: &[u8], trigger: &[u8], placement: &[u8]) {
    let matched = button_path(path, origin, trigger, placement);
    assert(matched ==> path@ == origin@ + (b"api/v1/triggers/public/"@ + (trigger@ + (b"/button/"@ + placement@)))); // checks button_path_rule with trigger_button_client::check_button_path in trigger_assets::button::button_referrer_binds_exact_trigger_and_placement_before_decoding_options
}

pub fn check_button_referrer_plan() {
    let accepted = button_referrer_plan(b"x", b"x", b"a", b"b");
    assert(accepted is AcceptOrigin); // checks button_referrer_plan_rule with trigger_button_client::check_button_referrer_plan in trigger_assets::button::button_referrer_binds_exact_trigger_and_placement_before_decoding_options
    let rejected = button_referrer_plan(&[b'z'], &[b'x'], &[b'a'], &[b'b']);
    assert(!(rejected is AcceptOrigin));
}

pub fn check_button_text() {
    let defaults = button_text(None, None);
    assert(defaults.is_some() && defaults.unwrap().0@ == "en"@ && defaults.unwrap().1@ == "Open in CMA"@); // checks button_text_rule with trigger_button_client::check_button_text in trigger_assets::button::frame_keeps_code_static_and_does_not_record_intent
    let localized = button_text(Some("zh"), Some("try"));
    assert(localized.is_some() && localized.unwrap().0@ == "zh"@ && localized.unwrap().1@ == "试用 CMA"@);
    let unknown = button_text(Some("unknown"), None);
    assert(unknown.is_none());
}

pub fn check_registered_button_parent() {
    let header = HeaderObservation { first: None, repeated: false };
    let mismatched = registered_button_parent(Some("other"), "parent", header);
    assert(!mismatched); // checks registered_button_parent_rule with trigger_button_client::check_registered_button_parent in trigger_assets::button::deny_unregistered_or_direct_frame_navigation
    let matching = registered_button_parent(Some("parent"), "parent", header);
    let duplicate = registered_button_parent(Some("parent"), "parent",
        HeaderObservation { first: Some(b"parent"), repeated: true });
    assert(matching && !duplicate);
}

pub fn check_button_post_headers() {
    let site = HeaderObservation { first: Some(b"same-origin"), repeated: false };
    let content = HeaderObservation {
        first: Some(b"application/x-www-form-urlencoded"), repeated: false,
    };
    let absent = HeaderObservation { first: None, repeated: false };
    let valid = button_post_headers(site, content, absent);
    let disabled = button_post_headers(site, content,
        HeaderObservation { first: Some(b"?1"), repeated: true });
    assert(!disabled); // checks button_post_headers_rule with trigger_button_client::check_button_post_headers in trigger_assets::button::malformed_and_speculative_posts_are_inert
    assert(valid);
}


pub fn check_trigger_navigation_headers() {
    let document = HeaderObservation { first: Some(b"document"), repeated: false };
    let navigate = HeaderObservation { first: Some(b"navigate"), repeated: false };
    let normal = NavigationHeaders {
        mode: navigate, destination: document, purpose: false, speculative: false,
    };
    let prefetch = NavigationHeaders { purpose: true, ..normal };
    let denied = trigger_navigation_headers(prefetch, b"document");
    assert(!denied); // checks trigger_navigation_headers_rule with trigger_button_client::check_trigger_navigation_headers in trigger_assets::button::deny_unregistered_or_direct_frame_navigation
    let allowed = trigger_navigation_headers(normal, b"document");
    let duplicate = NavigationHeaders {
        destination: HeaderObservation { repeated: true, ..document }, ..normal
    };
    let mismatched = trigger_navigation_headers(duplicate, b"document");
    assert(allowed && !mismatched);
}

pub fn check_trigger_entry_user_navigation() {
    let document = HeaderObservation { first: Some(b"document"), repeated: false };
    let navigate = HeaderObservation { first: Some(b"navigate"), repeated: false };
    let normal = NavigationHeaders {
        mode: navigate, destination: document, purpose: false, speculative: false,
    };
    let no_user = HeaderObservation { first: None, repeated: false };
    let without_activation = trigger_entry_user_navigation(no_user, normal);
    assert(!without_activation); // checks trigger_entry_user_navigation_rule with trigger_button_client::check_trigger_entry_user_navigation in trigger_assets::trigger_navigation_respects_activation_and_owner_standing
    let active = HeaderObservation { first: Some(b"?1"), repeated: false };
    let deliberate = trigger_entry_user_navigation(active, normal);
    assert(deliberate);
}

pub fn check_trigger_owner_standing() {
    let unavailable = trigger_owner_standing(Err::<bool, u8>(1));
    assert(!unavailable); // checks trigger_owner_standing_rule with trigger_button_client::check_trigger_owner_standing in trigger_assets::trigger_navigation_respects_activation_and_owner_standing
    let erasing = trigger_owner_standing(Ok::<bool, u8>(true));
    let live = trigger_owner_standing(Ok::<bool, u8>(false));
    assert(!erasing && live);
}


pub fn check_trigger_consume_origin(site: &[u8]) {
    let origin = HeaderObservation { first: Some(b"fixture-origin"), repeated: false };
    let given = trigger_consume_origin(origin, b"fixture-origin", Some(site));
    assert(given ==> site@ == b"same-origin"@); // checks trigger_consume_origin_rule with trigger_button_client::check_trigger_consume_origin in trigger_assets::trigger_intent_consume_requires_same_origin
    let same = trigger_consume_origin(origin, b"fixture-origin", Some(b"same-origin"));
    let absent = trigger_consume_origin(origin, b"fixture-origin", None);
    assert(same && absent);
}

pub fn check_first_entry_cookie() {
    let entries = [("other", "ignored"), ("entry", "old"), ("entry", "new")];
    let first = first_entry_cookie(entries.into_iter(), "entry");
    assert(first.is_some() && first.unwrap()@ == "old"@); // checks first_entry_cookie_rule with trigger_button_client::check_first_entry_cookie in trigger_assets::malformed_first_named_intent_cookie_does_not_fall_back
    let absent = first_entry_cookie(entries.into_iter(), "missing");
    assert(absent.is_none());
}

pub fn check_trigger_placement() {
    let retired = trigger_placement(Some("retired"));
    assert(!retired); // checks trigger_placement_rule with trigger_button_client::check_trigger_placement in trigger_assets::trigger_navigation_respects_activation_and_owner_standing
    let live = trigger_placement(None::<&str>);
    assert(live);
}


pub fn check_trigger_published() {
    use TriggerAvailabilityObservation::{Draft, Published, Retired};
    let retired = trigger_published(Retired);
    assert(!retired); // checks trigger_published_rule with trigger_button_client::check_trigger_published in trigger_assets::trigger_navigation_respects_activation_and_owner_standing
    let draft = trigger_published(Draft);
    let published = trigger_published(Published);
    assert(!draft && published);
}


pub fn check_trigger_cookie_attributes() {
    proof {
        reveal_strlit("");
        reveal_strlit("fixture");
        reveal_strlit("https");
        reveal_strlit("http");
    }
    let secured = trigger_cookie_attributes("https", "fixture");
    assert(secured.0@ == "__Host-"@); // checks trigger_cookie_attributes_rule with trigger_button_client::check_trigger_cookie_attributes in trigger_assets::button::same_origin_form_records_only_a_deliberate_non_review_click
    assert(secured.1@ == "; Secure"@ && secured.2 == 600);
    let plain = trigger_cookie_attributes("http", "");
    assert(plain.0@ == ""@ && plain.1@ == ""@ && plain.2 == 0);
}


pub fn check_trigger_navigation_ids() {
    let public: &[u8] = &[b'p', b'u', b'b', b'_', b'a'];
    let placement: &[u8] = &[b'p', b'l', b'c', b'_', b'b'];
    let valid = trigger_navigation_ids(public, placement);
    assert(valid); // checks trigger_navigation_ids_rule with trigger_button_client::check_trigger_navigation_ids in trigger_assets::trigger_navigation_respects_activation_and_owner_standing
    let wrong_namespace = trigger_navigation_ids(public, public);
    assert(!wrong_namespace);
}

}

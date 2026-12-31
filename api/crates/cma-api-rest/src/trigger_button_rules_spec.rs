verus! {

pub open spec fn button_referrer_header_rule(
    first: Option<&str>,
    repeated: bool,
    result: Option<&str>,
) -> bool {
    &&& (result.is_some() <==> first.is_some() && !repeated)
    &&& (result.is_some() ==> result == first)
}

pub open spec fn button_host_byte(byte: u8) -> bool {
    ||| b'0' <= byte <= b'9'
    ||| b'A' <= byte <= b'Z'
    ||| b'a' <= byte <= b'z'
    ||| byte == b'.'
    ||| byte == b'-'
}

pub open spec fn button_csp_host_rule(host: Seq<u8>, result: bool) -> bool {
    result <==> forall|i: int| 0 <= i < host.len() ==> button_host_byte(#[trigger] host[i])
}

pub open spec fn button_https_origin_rule(
    scheme: &str,
    username: &str,
    password: Option<&str>,
    host: Option<&[u8]>,
    result: bool,
) -> bool {
    &&& (result ==> scheme@ == "https"@ && username@.len() == 0)
    &&& (result ==> password.is_none() && host.is_some())
    &&& (result && host.is_some() ==> button_csp_host_rule(host.unwrap()@, true))
    &&& (scheme@ == "https"@ && username@.len() == 0 && password.is_none()
        && host.is_some() && button_csp_host_rule(host.unwrap()@, true) ==> result)
}

pub open spec fn button_query_offset_rule(value: Seq<u8>, offset: usize) -> bool {
    &&& offset <= value.len()
    &&& (offset < value.len() ==> value[offset as int] == b'?')
    &&& forall|i: int| 0 <= i < offset ==> #[trigger] value[i] != b'?'
}

pub open spec fn button_path_prefix_rule(
    value: Seq<u8>, prefix: Seq<u8>, result: Option<&[u8]>,
) -> bool {
    &&& (result.is_some() <==> prefix.len() <= value.len() && prefix == value.take(prefix.len() as int))
    &&& (result.is_some() ==> result.unwrap()@ == value.skip(prefix.len() as int))
}

pub open spec fn button_expected_path(
    origin: Seq<u8>, trigger: Seq<u8>, placement: Seq<u8>,
) -> Seq<u8> {
    origin + (b"api/v1/triggers/public/"@ + (trigger + (b"/button/"@ + placement)))
}

pub open spec fn button_path_rule(
    path: Seq<u8>, origin: Seq<u8>, trigger: Seq<u8>, placement: Seq<u8>, result: bool,
) -> bool {
    result <==> path == button_expected_path(origin, trigger, placement)
}

pub open spec fn button_path_has_exact_identity(
    value: Seq<u8>, path: Seq<u8>, offset: int,
) -> bool {
    &&& 0 <= offset <= value.len()
    &&& offset <= usize::MAX
    &&& button_query_offset_rule(value, offset as usize)
    &&& value.take(offset) == path
}




pub open spec fn button_referrer_plan_rule(
    value: Seq<u8>, origin: Seq<u8>, trigger: Seq<u8>, placement: Seq<u8>,
    result: ReferrerPlan,
) -> bool {
    let path = button_expected_path(origin, trigger, placement);
    let end = path.len() as int;
    let button = button_path_has_exact_identity(value, path, end);
    &&& (result is AcceptOrigin <==> value == origin)
    &&& (result is Refuse <==> value != origin && !button)
    &&& (if let ReferrerPlan::CheckOptions(start) = result {
        button && start == if end < value.len() { end + 1 } else { end }
    } else {
        true
    })
}

pub open spec fn button_option_text(value: Option<&str>) -> Option<Seq<char>> {
    if let Some(text) = value { Some(text@) } else { None }
}

pub open spec fn button_label_text(result: Option<(&str, &str)>) -> Option<(Seq<char>, Seq<char>)> {
    if let Some((language, label)) = result { Some((language@, label@)) } else { None }
}

pub open spec fn button_text_rule(
    language: Option<&str>,
    label: Option<&str>,
    result: Option<(&str, &str)>,
) -> bool {
    let en = language.is_none() || button_option_text(language) == Some("en"@);
    let zh = button_option_text(language) == Some("zh"@);
    let open = label.is_none() || button_option_text(label) == Some("open"@);
    let try_button = button_option_text(label) == Some("try"@);
    let output = button_label_text(result);
    &&& (output == Some(("en"@, "Open in CMA"@)) <==> en && open)
    &&& (output == Some(("en"@, "Try with CMA"@)) <==> en && try_button)
    &&& (output == Some(("zh"@, "在 CMA 中打开"@)) <==> zh && open)
    &&& (output == Some(("zh"@, "试用 CMA"@)) <==> zh && try_button)
    &&& (result.is_some() <==> (en || zh) && (open || try_button))
}

pub open spec fn registered_button_parent_rule(
    registered: Option<&str>, parent: &str, origin: HeaderObservation, result: bool,
) -> bool {
    result <==> button_option_text(registered) == Some(parent@)
        && (origin.first.is_none() || header_field_matches(origin, vstd::utf8::encode_utf8(parent@)))
}

pub open spec fn header_field_matches(observed: HeaderObservation, expected: Seq<u8>) -> bool {
    observed.first.is_some() && !observed.repeated && observed.first.unwrap()@ == expected
}

pub open spec fn button_post_headers_rule(
    site: HeaderObservation, content: HeaderObservation, activation: HeaderObservation, result: bool,
) -> bool {
    result <==> header_field_matches(site, b"same-origin"@)
        && header_field_matches(content, b"application/x-www-form-urlencoded"@)
        && (activation.first.is_none() || header_field_matches(activation, b"?1"@))
}

pub open spec fn trigger_navigation_headers_rule(
    headers: NavigationHeaders, destination: Seq<u8>, result: bool,
) -> bool {
    result <==> header_field_matches(headers.mode, b"navigate"@)
        && header_field_matches(headers.destination, destination)
        && !headers.purpose && !headers.speculative
}

pub open spec fn trigger_entry_user_navigation_rule(
    user: HeaderObservation, headers: NavigationHeaders, result: bool,
) -> bool {
    result <==> header_field_matches(user, b"?1"@)
        && trigger_navigation_headers_rule(headers, b"document"@, true)
}

pub open spec fn trigger_owner_standing_rule<E>(standing: Result<bool, E>, result: bool) -> bool {
    result <==> standing == Ok(false)
}

pub open spec fn trigger_consume_origin_rule(
    header: HeaderObservation, expected: Seq<u8>, site: Option<&[u8]>, result: bool,
) -> bool {
    result <==> header_field_matches(header, expected)
        && (site.is_none() || site.unwrap()@ == b"same-origin"@)
}

#[verifier::prophetic]
pub open spec fn cookie_observations<I: Iterator>(iter: &I) -> Seq<I::Item> {
    vstd::std_specs::iter::IteratorSpec::remaining(iter)
}

pub open spec fn cookie_observation_laws<I: Iterator>(iter: &I) -> bool {
    vstd::std_specs::iter::IteratorSpec::obeys_prophetic_iter_laws(iter)
}

pub open spec fn cookie_at_first_match(
    entries: Seq<(&str, &str)>, expected: Seq<char>, offset: int,
) -> bool {
    &&& 0 <= offset < entries.len()
    &&& entries[offset].0@ == expected
    &&& forall|i: int| 0 <= i < offset ==> (#[trigger] entries[i]).0@ != expected
}

pub open spec fn first_entry_cookie_rule(
    entries: Seq<(&str, &str)>, expected: Seq<char>, result: Option<&str>,
) -> bool {
    &&& (result.is_none() <==> forall|i: int| 0 <= i < entries.len()
        ==> (#[trigger] entries[i]).0@ != expected)
    &&& (result.is_some() ==> exists|i: int| #[trigger] cookie_at_first_match(entries, expected, i)
        && entries[i].1 == result.unwrap())
}

pub open spec fn trigger_placement_rule<T>(retired_at: Option<T>, result: bool) -> bool {
    result <==> retired_at.is_none()
}

pub open spec fn trigger_published_rule(
    availability: TriggerAvailabilityObservation, result: bool,
) -> bool {
    result <==> availability == TriggerAvailabilityObservation::Published
}

pub open spec fn trigger_cookie_attributes_rule(
    scheme: &str, value: &str, result: (&str, &str, u64),
) -> bool {
    &&& ((result.0@ == "__Host-"@) <==> scheme@ == "https"@)
    &&& ((result.1@ == "; Secure"@) <==> scheme@ == "https"@)
    &&& (scheme@ != "https"@ ==> result.0@.len() == 0 && result.1@.len() == 0)
    &&& result.2 == if value@.len() == 0 { 0u64 } else { 600u64 }
}

pub open spec fn trigger_navigation_ids_rule(
    public_id: &str, placement_id: &str, result: bool,
) -> bool {
    crate::entry_ids_rule(
        vstd::utf8::encode_utf8(public_id@), vstd::utf8::encode_utf8(placement_id@), result,
    )
}

}

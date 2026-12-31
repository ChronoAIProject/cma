verus! {
pub open spec fn retained_owner_api_rule(authority: Option<&[u8]>, result: bool) -> bool {
    result <==> match authority {
        Some(value) => crate::rules::prefix_matches(value@, b"owner-api:"@),
        None => false,
    }
}

pub open spec fn retirement_service_replacement_rule(
    service: &str, selected: Option<(&str, &str)>, result: Option<&str>,
) -> bool {
    &&& (result.is_some()) <==> (selected.is_some() && service@ == selected.unwrap().0@)
    &&& result.is_some() ==> result == Some(selected.unwrap().1)
}

pub open spec fn retirement_scope_entry_rule(service: &[u8], result: (u64, &[u8])) -> bool {
    result.0 as int == service@.len() && result.1 == service
}

pub open spec fn retirement_owner_for_baseline_rule<T>(available: bool, owner: T, result: Option<T>) -> bool {
    &&& result.is_some() == available
    &&& available ==> result == Some(owner)
}
}

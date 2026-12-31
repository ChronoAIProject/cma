verus! {

pub open spec fn runtime_image_source_rule(
    custom: Option<&str>,
    pool: Option<&str>,
    result: ImageSource<'_>,
) -> bool {
    match result {
        ImageSource::Custom(image) => custom == Some(image),
        ImageSource::NativePool(image) => custom.is_none() && pool == Some(image),
        ImageSource::RetainedClaim => custom.is_none() && pool.is_none(),
    }
}

pub open spec fn runtime_materialized_image_rule(
    custom: Option<&str>, pool: Option<&str>, claim: Option<&str>, binding: Option<&str>,
    result: Option<&str>,
) -> bool {
    let backing = pool.is_some() || claim.is_some();
    match result {
        None => custom.is_none() && !backing,
        Some(image) =>
            (custom.is_some() && image@ == custom.unwrap()@)
            || (custom.is_none() && backing && (
                (binding.is_some() && image@ == binding.unwrap()@)
                || (binding.is_none() && pool.is_some() && image@ == pool.unwrap()@)
                || (binding.is_none() && pool.is_none() && claim.is_some() && image@ == claim.unwrap()@)
            )),
    }
}

pub open spec fn runtime_tool_endpoint_rule(
    source: CredentialSource<'_>,
    result: Option<&str>,
) -> bool {
    match source {
        CredentialSource::Binding(endpoint) => result == endpoint,
        _ => result.is_none(),
    }
}

pub open spec fn runtime_own_credentials_rule(access: ModelAccess, result: bool) -> bool {
    result <==> access is OwnCredentials
}

pub open spec fn runtime_profile_options_rule(
    effort: ThinkingEffort, permission: ProfilePermission, access: ProfileModelAccess,
    result: (ReasoningEffort, RuntimePermission, bool),
) -> bool {
    &&& (result.0 is Minimal <==> effort is Minimal)
    &&& (result.0 is Low <==> effort is Low)
    &&& (result.0 is Medium <==> effort is Medium)
    &&& (result.0 is High <==> effort is High)
    &&& (result.0 is XHigh <==> effort is XHigh)
    &&& (result.1 is Autonomous <==> permission is Autonomous)
    &&& (result.2 <==> access is OwnCredentials)
}
}

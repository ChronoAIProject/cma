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

}

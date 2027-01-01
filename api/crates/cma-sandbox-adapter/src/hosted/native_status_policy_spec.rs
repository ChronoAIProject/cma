verus! {

pub open spec fn native_status_reuse_rule(owned: bool, direct: bool, shared: bool, allowed: bool) -> bool {
    !allowed <==> owned || direct || !shared
}

pub open spec fn native_status_identity_rule(
    bound_id: Option<&str>, bound_digest: Option<&str>,
    sandbox_id: &str, request_digest: &str, matches: bool,
) -> bool {
    matches <==> bound_id is Some && bound_id->Some_0@ == sandbox_id@
        && bound_digest is Some && bound_digest->Some_0@ == request_digest@
}

}

verus! {

pub open spec fn home_finality_scope_rule(original: &str, configured: &str, matched: bool) -> bool {
    matched <==> original@ == configured@
}

pub open spec fn home_delete_authority_rule(
    original: &str, configured: &str, operation_id: &str, allowed: bool,
) -> bool {
    allowed == (original@ == configured@
        && cma_runtime_wire::provider_finality::provider_finality_identifier_rule(operation_id@))
}

pub open spec fn home_claim_key(fields: HomeClaimFields) -> (Seq<char>, Seq<char>, Seq<char>, Seq<char>) {
    (fields.volume_id@, fields.request_digest@, fields.reference@, fields.generation@)
}

pub open spec fn home_delete_fence_rule<'a>(
    recorded: HomeClaimFields<'a>, observed: HomeClaimFields<'_>, deleting: bool,
    version: Option<&'a str>, fence: Option<HomeDeleteFence<'a>>,
) -> bool {
    let qualified = home_claim_key(recorded) == home_claim_key(observed)
        && !recorded.native && !observed.native && !deleting
        && version is Some && version->Some_0@.len() > 0;
    match fence {
        None => !qualified,
        Some(target) => qualified && target.reference == recorded.reference
            && target.uid == recorded.generation && version == Some(target.resource_version),
    }
}

pub open spec fn home_claim_absence_rule<T, E>(observed: Result<Option<T>, E>, result: Result<bool, E>) -> bool {
    match observed {
        Ok(None) => result == Ok(true),
        Ok(Some(_)) => result == Ok(false),
        Err(error) => result == Err(error),
    }
}

}

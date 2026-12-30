verus! {

pub open spec fn account_key_identity_rule<T>(
    independent_expiry: Option<Option<T>>,
    bound: bool,
    id: Option<&str>,
    digest: bool,
    result: Option<(&str, Option<T>)>,
) -> bool {
    let eligible = independent_expiry is Some && !bound && digest && id is Some;
    match result {
        None => !eligible,
        Some((key, expiry)) => eligible && id == Some(key) && independent_expiry == Some(expiry),
    }
}

pub open spec fn account_read_route_rule(method: &str, path: &str, proxy: bool, key: bool, export: bool, result: AccountReadRoute) -> bool {
    let direct_get = method@ == "GET"@ && !proxy && key;
    let session = path@ == "/auth/session"@;
    let account = path@ == "/api/v1/account/quota"@ || path@ == "/api/v1/account/legal-consent"@ || path@ == "/api/v1/account/deletion"@;
    let export_route = path@ == "/api/v1/account/privacy-export"@ || path@ == "/api/v1/account/privacy-export/agents/{id}/transcript"@;
    let audited = account || (export && export_route);
    &&& result is Session ==> direct_get && session
    &&& result is Audit ==> direct_get && audited
    &&& result is Refuse ==> !direct_get || !(session || audited)
}

pub open spec fn deletion_read_access_rule(owner: bool, read: bool, method: &str, path: &str, result: bool) -> bool {
    let key_status_read = read && method@ == "GET"@ && path@ == "/api/v1/account/deletion"@;
    &&& result ==> owner || key_status_read
    &&& owner || key_status_read ==> result
}

pub open spec fn bot_key_route_rule(method: &str, route: &str, manage: bool, result: BotKeyRoute) -> bool {
    let collection = route@ == "/api/v1/bots"@;
    let detail = route@ == "/api/v1/bots/{bot_id}"@;
    let local = (method@ == "GET"@ || method@ == "HEAD"@) && (collection || detail);
    let create = method@ == "POST"@ && collection;
    &&& result is Refuse ==> !manage
    &&& result is ReadLocally ==> manage && local
    &&& result is AttachLogin ==> manage && create
    &&& result is VerifyLogin ==> manage && !(create || local)
}

pub open spec fn lookup_subject_rule(expected: &SubjectId, observed: &SubjectId, result: bool) -> bool {
    result == (expected.0@ =~= observed.0@)
}

pub open spec fn creation_key_readback_rule(owner: &SubjectId, observed_owner: &SubjectId, id: &str, observed_id: Option<&str>, sandbox: bool, result: bool) -> bool {
    let same_owner = owner.0@ =~= observed_owner.0@;
    let same_key = match observed_id { Some(observed) => observed@ == id@, None => false };
    &&& result ==> same_owner && same_key && sandbox
    &&& same_owner && same_key && sandbox ==> result
}

pub open spec fn privacy_export_visible_rule(caller: &SubjectId, owner: Option<&SubjectId>, reader: Option<&SubjectId>, erasing: bool, enabled: bool, sandbox: bool, result: bool) -> bool {
    let owner_match = match owner { Some(owner) => owner.0@ =~= caller.0@, None => false };
    let reader_match = match reader { Some(reader) => reader.0@ =~= caller.0@, None => false };
    &&& result ==> !erasing && enabled && sandbox && (owner_match || reader_match)
    &&& !erasing && enabled && sandbox && (owner_match || reader_match) ==> result
}

pub open spec fn subscription_audit_rule(person: bool, signed: bool, id: Option<&str>, result: Option<(&str, Option<&str>)>) -> bool {
    match result {
        None => !person && id is None,
        Some((label, key)) => {
            &&& person ==> key is None && label@ == (if signed { "signed_person"@ } else { "owner"@ })
            &&& !person ==> key == id && key is Some && label@ == "agent_key"@
        },
    }
}

pub open spec fn optional_expiry_rule(remaining: Option<Option<u128>>, result: bool) -> bool {
    let timed_live = exists |nanos: u128| remaining == Some(Some(nanos)) && nanos > 0;
    result == (remaining is None || timed_live)
}

pub open spec fn creation_ceiling_rule(live: bool, ceiling: Option<bool>, result: bool) -> bool {
    &&& result ==> live && !(ceiling == Some(false))
    &&& live && (ceiling is None || ceiling == Some(true)) ==> result
}

pub open spec fn creation_recheck_rule(status: u16, key: bool, result: CreationRecheck) -> bool {
    let readable = 200 <= status < 300 || status == 409;
    &&& result is None ==> !readable
    &&& result is Standing ==> readable && !key
    &&& result is StandingAndKey ==> readable && key
}

pub open spec fn approval_scope_refusal_rule(
    missing_grant: bool, unavailable: bool, status: Option<u16>, result: ApprovalScopeRefusal,
) -> bool {
    let connect = missing_grant || status == Some(409);
    let owner = !connect && status == Some(401);
    let retry = !connect && !owner && (unavailable || status == Some(429)
        || (status is Some && 500 <= status->Some_0 <= 599));
    &&& result is ConnectionRequired ==> connect
    &&& result is OwnerRequired ==> owner
    &&& result is Unavailable ==> retry
    &&& result is Forbidden ==> !(connect || owner || retry)
}

pub open spec fn bot_scope_outcome_rule(provider: Option<Result<(), bool>>, result: BotScopeOutcome) -> bool {
    let has_answer = provider is Some;
    let verdict = provider->Some_0;
    let permanent = has_answer && verdict is Err && !verdict->Err_0;
    let accepted = has_answer && verdict is Ok;
    &&& result is Allow ==> accepted
    &&& result is Forbidden ==> permanent
    &&& result is Unavailable ==> !(accepted || permanent)
}

pub open spec fn owner_link_key_route_rule(method: &str, path: &str, result: bool) -> bool {
    let status_read = method@ == "GET"@ && path@ == "/auth/service-authorization"@;
    let link_request = method@ == "POST"@ && path@ == "/auth/service-authorization/start"@;
    &&& result ==> status_read || link_request
    &&& status_read || link_request ==> result
}

pub open spec fn owner_link_selectors_rule(digest_bytes: usize, purpose: Option<&str>, result: bool) -> bool {
    let known = match purpose { Some(purpose) => purpose@ == "skill_catalog"@, None => true };
    &&& result ==> digest_bytes == 64 && known
    &&& digest_bytes == 64 && known ==> result
}

pub open spec fn owner_link_status_rule(unreadable: bool, missing: bool, result: &str) -> bool {
    &&& unreadable ==> result@ == "unknown"@
    &&& !unreadable && missing ==> result@ == "authorization_required"@
    &&& !unreadable && !missing ==> result@ == "authorized"@
}

pub open spec fn owner_review_rule(link_current: bool, confirmed: Option<bool>, missing: bool, result: OwnerReview) -> bool {
    &&& result is Begin ==> link_current && confirmed == Some(true) && missing
    &&& result is Show ==> link_current && confirmed is None
    &&& result is Changed ==> !link_current || (confirmed is Some && !(confirmed == Some(true) && missing))
}

pub open spec fn signed_person_quota_rule(proxy: bool, person: bool, bound: bool, method: &str, path: &str, result: bool) -> bool {
    let vouched = proxy && person && !bound;
    let limits = method@ == "GET"@ && path@ == "/api/v1/account/quota"@;
    &&& result ==> vouched && limits
    &&& vouched && limits ==> result
}

pub open spec fn owner_link_requires_services_rule(required_count: usize, allowed: bool) -> bool {
    allowed <==> required_count >= 1
}

pub open spec fn owner_link_previous_matches_rule(current: &str, previous: Option<&str>, matches: bool) -> bool {
    !matches <==> (previous matches Some(original) && original@ != current@)
}

pub open spec fn retained_owner_access_rule(owner_authority: bool, sandbox_access: bool, allowed: bool) -> bool {
    !allowed <==> (!owner_authority || !sandbox_access)
}


pub open spec fn has_service_key(keys: Seq<&str>, key: &str) -> bool {
    exists|i: int| 0 <= i < keys.len() && #[trigger] keys[i]@ == key@
}

pub open spec fn owner_link_service_scope_rule(
    required: Seq<&str>, reported: Seq<&str>, missing: Seq<&str>, accepted: bool,
) -> bool {
    let full_selection = required.len() == reported.len()
        && forall|i: int| 0 <= i < reported.len() ==> #[trigger] reported[i]@ == required[i]@;
    let missing_are_selected =
        forall|i: int| 0 <= i < missing.len() ==> has_service_key(required, #[trigger] missing[i]);
    accepted <==> (required.len() > 0 && full_selection && missing_are_selected)
}

pub open spec fn owner_link_public_origin_rule(
    scheme: &str, path: &str, serialized: &str, configured: &str, accepted: bool,
) -> bool {
    let at_public_root = scheme@ == "https"@ && path@ == "/"@;
    let same_origin = serialized@ == configured@;
    !accepted <==> (!at_public_root || !same_origin)
}

pub open spec fn owner_link_length_rule(bytes: usize, accepted: bool) -> bool {
    !accepted <==> bytes > 7500
}


pub open spec fn service_account_read_rule(
    key_reader: bool, retained: bool, subject: &str, authority: Option<&str>, result: ServiceAccountRead,
) -> bool {
    let owner = retained && (authority matches Some(owner) && owner@ == subject@);
    &&& result is DirectKey <==> key_reader
    &&& result is RetainedOwner <==> !key_reader && owner
    &&& result is Forbidden <==> !key_reader && !owner
}

pub open spec fn service_account_management_path_rule(
    key: bool, path: &str, query: Option<&str>, fragment: Option<&str>, allowed: bool,
) -> bool {
    !allowed <==> (key && (path@ != "/settings/consents"@ || query is Some || fragment is Some))
}


pub open spec fn service_account_session_rule(
    subject: &str, observed: &str, remaining: Option<u128>, live: bool,
) -> bool {
    live <==> (subject@ == observed@ && remaining is Some && remaining->Some_0 > 0)
}

pub open spec fn service_origin_identity(origin: &ServiceOrigin) -> (Seq<char>, Seq<char>, u16) {
    (origin.scheme@, origin.host@, origin.port)
}

pub open spec fn service_account_provider_origin_rule(
    actual: &ServiceOrigin, configured: &ServiceOrigin,
    username: &str, password: Option<&str>, allowed: bool,
) -> bool {
    &&& allowed ==> actual.scheme@ == "https"@ && username@.len() == 0 && password is None
    &&& allowed ==> service_origin_identity(actual) == service_origin_identity(configured)
    &&& actual.scheme@ == "https"@ && username@.len() == 0 && password is None
        && service_origin_identity(actual) == service_origin_identity(configured) ==> allowed
}

} // verus!

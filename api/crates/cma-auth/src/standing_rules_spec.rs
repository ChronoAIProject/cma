use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn erasure_exception(method: &str, path: &str) -> bool {
    (path@ =~= "/auth/logout"@ && (method@ =~= "GET"@ || method@ =~= "POST"@))
        || (method@ =~= "GET"@ && (path@ =~= "/auth/session"@ || path@ =~= "/api/v1/account/deletion"@))
}

pub open spec fn standing_gate_rule(method: &str, path: &str, owner: bool, result: StandingGate) -> bool {
    let read = method@ =~= "GET"@ || method@ =~= "HEAD"@;
    let deletion = path@ =~= "/api/v1/account/deletion"@
        && (method@ =~= "GET"@ || method@ =~= "POST"@);
    let refuses = deletion && !owner;
    let bypasses = !refuses && (deletion || erasure_exception(method, path));
    ((result is RequiresOwnerSession) == refuses)
        && ((result is Allow) == bypasses)
        && ((result is Read) == (!refuses && !bypasses && read))
        && ((result is Write) == (!refuses && !bypasses && !read))
}

pub open spec fn deletion_entitlement_rule(
    caller: &SubjectId,
    authority: Option<&SubjectId>,
    enabled: bool,
    result: bool,
) -> bool {
    result == (enabled && authority is Some && authority->Some_0.0@ =~= caller.0@)
}

/// The published capability tags, expressed as pairs in the session wire contract.
pub open spec fn entitlement_name(capability: Capability, name: &str) -> bool {
    set![
        ("configure_platform"@, Capability::ConfigurePlatform),
        ("control_any_sandbox"@, Capability::ControlAnySandbox),
        ("create_sandbox"@, Capability::CreateSandbox),
        ("delete_own_sandbox"@, Capability::DeleteOwnSandbox),
        ("launch_triggers"@, Capability::LaunchTriggers),
        ("manage_gateway_records"@, Capability::ManageGatewayRecords),
        ("manage_own_bots"@, Capability::ManageOwnBots),
        ("manage_own_profiles"@, Capability::ManageOwnProfiles),
        ("manage_provider_bindings"@, Capability::ManageProviderBindings),
        ("publish_triggers"@, Capability::PublishTriggers),
        ("read_activity_log"@, Capability::ReadActivityLog),
        ("read_all_sandboxes"@, Capability::ReadAllSandboxes),
        ("read_event_log"@, Capability::ReadEventLog),
        ("read_runtime_inventory"@, Capability::ReadRuntimeInventory),
        ("read_user_directory"@, Capability::ReadUserDirectory),
        ("use_binding_conversations"@, Capability::UseBindingConversations),
        ("use_own_sandboxes"@, Capability::UseOwnSandboxes),
    ].contains((name@, capability))
}

pub open spec fn response_command_route(method: &str, matched: Option<&str>) -> bool {
    let routes = seq![
        "/api/v2/responses"@, "/api/v2/agents/{agent_id}/responses"@,
        "/api/v2/agents/{agent_id}/responses/{response_id}/controls"@,
        "/api/v2/agents/{agent_id}/responses/{response_id}/interrupt"@,
        "/api/v2/agents/{agent_id}/responses/{response_id}/queued-cancellation"@,
        "/api/v2/agents/{agent_id}/responses/{response_id}/queued-input"@,
        "/api/v2/agents/{agent_id}/responses/{response_id}/send-now"@,
    ];
    method@ =~= "POST"@ && matched is Some && routes.contains(matched->Some_0@)
}

pub open spec fn agent_command_route(method: &str, matched: Option<&str>) -> bool {
    let routes = seq![
        "/api/v1/agents/{id}/input"@, "/api/v1/agents/{id}/steer"@,
        "/api/v1/agents/{id}/interrupt"@, "/api/v1/agents/{id}/approvals/{request_id}"@,
    ];
    method@ =~= "POST"@ && matched is Some && routes.contains(matched->Some_0@)
}

pub open spec fn sandbox_deferral_rule(
    enabled: bool, method: &str, route: Option<&str>, unbound: bool,
    authorized: bool, key: bool, result: bool,
) -> bool {
    result == (enabled && unbound && authorized && key && method@ =~= "DELETE"@
        && route is Some && route->Some_0@ =~= "/api/v1/sandboxes/{id}"@)
}

pub open spec fn may_check_direct_command(facts: &DirectCommandDeferral) -> bool {
    facts.enabled && facts.unbound && facts.can_use_sandboxes && facts.independent
        && agent_command_route(facts.method, facts.route)
}

pub open spec fn direct_command_deferral_rule(
    facts: &DirectCommandDeferral,
    command_authority: bool,
    key: bool,
    result: bool,
) -> bool {
    result == (may_check_direct_command(facts) && command_authority && key)
}

pub open spec fn post_auth_schedule_rule(
    command: &DirectCommandDeferral, can_delete: bool, command_authority: bool, key: bool,
    schedule: PostAuthReadSchedule,
) -> bool {
    let direct = may_check_direct_command(command) && command_authority && key;
    let response = command.unbound && response_command_route(command.method, command.route);
    let agent = command.unbound && agent_command_route(command.method, command.route);
    let deletion = command.enabled && command.unbound && can_delete && key
        && command.method@ == "DELETE"@ && command.route is Some
        && command.route->Some_0@ == "/api/v1/sandboxes/{id}"@;
    &&& (schedule is DirectCommand) == direct
    &&& (schedule is ResponseSubmission) == (!direct && response)
    &&& (schedule is AgentCommand) == (!direct && !response && agent)
    &&& (schedule is SandboxDeletion) == (!direct && !response && !agent && deletion)
    &&& (schedule is Concurrent) == (!direct && !response && !agent && !deletion)
}

pub open spec fn post_auth_inventory_template_rule(
    method: &str, template: Option<&str>, eligible: bool,
) -> bool {
    eligible == (method@ == "GET"@
        && (template matches Some(path) && path@ == "/api/v1/sandboxes"@))
}

pub open spec fn deferred_post_auth_rule<T, E>(
    opening: Option<T>, audit: Result<(), E>, action: DeferredPostAuthAction<T>,
) -> bool {
    match action {
        DeferredPostAuthAction::ReturnEvidence(task) => audit is Ok && task == opening,
        DeferredPostAuthAction::CheckStanding => audit is Err && opening is None,
        DeferredPostAuthAction::ResolveOpening(task) => audit is Err && opening == Some(task),
    }
}

pub open spec fn post_auth_audit_route_rule<T>(
    active: bool, verified_proxy: bool, provider: bool,
    source: &CredentialSource<T>, route: PostAuthAuditRoute,
) -> bool {
    let ordinary = active && !verified_proxy;
    let browser = source is Retained && provider;
    match route {
        PostAuthAuditRoute::Inactive => !active,
        PostAuthAuditRoute::Proxy => active && verified_proxy,
        PostAuthAuditRoute::Browser => ordinary && browser,
        PostAuthAuditRoute::Binding => ordinary && source is Binding,
        PostAuthAuditRoute::Independent => ordinary && source is Independent,
        PostAuthAuditRoute::Other => ordinary && !browser && !(source is Binding) && !(source is Independent),
    }
}

pub open spec fn post_auth_audit_attribution_rule(
    route: PostAuthAuditRoute, bearer: Option<&str>, attribution: Option<PostAuthAttribution>,
) -> bool {
    match attribution {
        None => route is Inactive,
        Some(fields) => match route {
            PostAuthAuditRoute::Inactive => false,
            PostAuthAuditRoute::Proxy => fields.channel is Api && fields.credential is IdentityProxy
                && fields.scope@ == "proxy"@,
            PostAuthAuditRoute::Browser => fields.channel is Web && fields.credential is WebSession
                && fields.scope@ == "personal"@,
            PostAuthAuditRoute::Binding => fields.channel is Service && fields.credential is BindingKey
                && fields.scope@ == "binding"@,
            PostAuthAuditRoute::Independent => {
                let key = bearer matches Some(token) && crate::rules::agent_key_prefix_rule(token.spec_bytes());
                fields.channel is Api && fields.scope@ == "personal"@
                    && (if key { fields.credential is AgentKey } else { fields.credential is DirectBearer })
            }
            PostAuthAuditRoute::Other => fields.channel is Unknown && fields.credential is Other
                && fields.scope@ == "unspecified"@,
        },
    }
}

pub open spec fn account_deletion_cache_header_rule(
    method: &str, path: &str, header: Option<&str>,
) -> bool {
    let account_deletion = path@ == "/api/v1/account/deletion"@
        && (method@ == "GET"@ || method@ == "POST"@);
    &&& (header is Some) == account_deletion
    &&& header matches Some(value) ==> value@ == "private, no-store"@
}

pub open spec fn peer_preview_refusal_rule(status: u16, store_failure: bool) -> bool {
    store_failure <==> status == 503
}

pub open spec fn peer_preview_release_rule<T>(
    observed: Option<(T, bool)>, released: Option<T>,
) -> bool {
    match released {
        Some(response) => observed == Some((response, true)),
        None => !(observed matches Some((_, live)) && live),
    }
}

pub open spec fn personal_inventory_route_rule(
    method: &str, path: &str, route: Option<PersonalInventoryRoute>,
) -> bool {
    let get = method@ == "GET"@;
    let agents = path@ == "/api/v1/agents"@;
    let sandboxes = path@ == "/api/v1/sandboxes"@;
    &&& (route == Some(PersonalInventoryRoute::Agents)) == (get && agents)
    &&& (route == Some(PersonalInventoryRoute::Sandboxes)) == (get && sandboxes)
    &&& (route is None) == (!get || (!agents && !sandboxes))
}

pub open spec fn personal_inventory_query_rule(
    route: PersonalInventoryRoute, key: &str, value: &str, allowed: bool,
) -> bool {
    allowed == (key@ != "organization"@
        && (route is Agents || key@ != "shared"@ || value@ == "false"@))
}

pub open spec fn opening_standing_check_rule(
    defer_inventory: bool,
    personal_inventory: bool,
    method: &str,
    route: Option<&str>,
    plan: OpeningStandingCheck,
) -> bool {
    let read_routes = seq![
        "/api/v1/sandboxes"@, "/api/v1/sandboxes/{id}"@, "/api/v1/workspaces/{id}"@,
        "/api/v1/agents"@, "/api/v1/agents/{id}/transcript"@,
        "/api/v2/agents/{agent_id}/responses/{response_id}/controls"@,
        "/api/v2/responses/{response_id}"@, "/api/v2/responses/{response_id}/events"@,
        "/api/v2/responses/{response_id}/output"@, "/api/v2/agents/{agent_id}/queued-inputs"@,
        "/api/v1/agui/events"@,
    ];
    let cached = defer_inventory && personal_inventory;
    let opening = agent_command_route(method, route)
        || (method@ == "GET"@ && route is Some && read_routes.contains(route->Some_0@));
    &&& (plan is CachedDenial) == cached
    &&& (plan is OpeningRead) == (!cached && opening)
    &&& (plan is AccountGate) == (!cached && !opening)
}

pub open spec fn account_standing_verdict_rule(erasing: Option<bool>, verdict: StandingVerdict) -> bool {
    &&& (verdict is Allow) == (erasing == Some(false))
    &&& (verdict is Erasing) == (erasing == Some(true))
    &&& (verdict is Unavailable) == (erasing is None)
}

pub open spec fn opening_standing_verdict_rule<T, E>(read: &Result<Option<T>, E>, verdict: StandingVerdict) -> bool {
    &&& (verdict is Allow) == (read is Ok && read->Ok_0 is Some)
    &&& (verdict is Erasing) == (read is Ok && read->Ok_0 is None)
    &&& (verdict is Unavailable) == (read is Err)
}

pub open spec fn post_auth_read_rule<S, C, R, A>(
    standing: Result<S, R>, audit: Result<(), A>, custody: C,
    result: Result<(S, C), PostAuthReadRefusal<R>>,
) -> bool {
    match result {
        Err(PostAuthReadRefusal::Standing(error)) => standing == Err(error),
        Err(PostAuthReadRefusal::AuditUnavailable) => standing is Ok && audit is Err,
        Ok((opening, observed)) => standing == Ok(opening) && audit is Ok && custody == observed,
    }
}

pub open spec fn sole_post_auth_key_rule(first: Option<&[u8]>, multiple: bool, key: Option<&[u8]>) -> bool {
    let eligible = !multiple && first is Some && cma_types::operation::visible_key(first->Some_0);
    match key {
        Some(key) => eligible && key@ =~= first->Some_0@,
        None => !eligible,
    }
}


pub open spec fn relay_entry_rule<Time, P>(
    source: &CredentialSource<Time>, peer: Option<&P>, browser: bool, provider: bool,
    entry: RelayEntry<P>,
) -> bool {
    let bound = source is RequestBoundRead;
    let browser_custody = provider && source is Retained;
    match entry {
        RelayEntry::Refuse => browser && (peer is Some || bound),
        RelayEntry::RecheckPeer(selected) => !browser && peer == Some(selected),
        RelayEntry::RequestBound => peer is None && bound && !browser,
        RelayEntry::RetainedProvider => peer is None && browser_custody,
        RelayEntry::ResolveFresh => peer is None && !bound && !browser_custody,
    }
}


pub open spec fn relay_authority_rule(
    current: &str, requested: &str, observed: Option<&[Capability]>,
    expected: Seq<Capability>, accepted: bool,
) -> bool {
    let identical = observed matches Some(actual) && actual@.len() == expected.len()
        && !(exists|i: int| 0 <= i < expected.len() && #[trigger] expected[i] != actual@[i]);
    accepted <==> current@ =~= requested@ && identical
}


pub open spec fn relay_peer_authority_rule<Time>(
    source: &CredentialSource<Time>, current: &str, requested: &str,
    published: Seq<Capability>, expected: Seq<Capability>, accepted: bool,
) -> bool {
    accepted <==> source is Retained && current@ =~= requested@ && published =~= expected
}


pub open spec fn relay_read_rule<T, E>(observed: Result<Option<T>, E>, read: RelayRead<T, E>) -> bool {
    match read {
        RelayRead::Current(value) => observed == Ok(Some(value)),
        RelayRead::Missing => observed is Ok && observed->Ok_0 is None,
        RelayRead::Unavailable(error) => observed is Err && observed->Err_0 == error,
    }
}


pub open spec fn relay_recheck_plan_rule<P, B, V>(
    peer: Option<&P>, browser: Option<&B>, verification: Option<&V>, plan: RelayRecheck<P, B, V>,
) -> bool {
    match plan {
        RelayRecheck::Peer(receipt) => peer == Some(receipt),
        RelayRecheck::Local { browser: retained, verification: original } => {
            peer is None && retained == browser && original == verification
        },
    }
}


pub open spec fn relay_custody_refusal_rule(
    failure: RelayCustodyFailure, refusal: RelayCustodyRefusal,
) -> bool {
    (refusal is Unauthorized) <==> failure is Changed
}

pub open spec fn retained_request_receipt_rule<Time, Receipt>(
    source: &CredentialSource<Time>, credential: Option<&str>,
    receipts: Seq<Receipt>, selected: Option<&Receipt>,
) -> bool {
    &&& selected.is_some() <==> source is Retained && credential is Some && receipts.len() == 1
    &&& selected matches Some(receipt) ==> *receipt == receipts.first()
}

pub open spec fn request_evidence_needed_rule<B, K, R, O, D>(
    browser: Option<&B>, bearer: Option<&K>, retained: Option<&R>,
    opening: Option<&O>, deferred: Option<&D>, needed: bool,
) -> bool {
    !needed <==> browser is None && bearer is None && retained is None
        && opening is None && deferred is None
}

pub open spec fn browser_successor_rule(
    previous_subject: &str, subject: &str, previous_incarnation: &str, incarnation: &str,
    previous_generation: u64, generation: u64, allowed: bool,
) -> bool {
    !allowed <==> !(subject@ =~= previous_subject@) || !(incarnation@ =~= previous_incarnation@)
        || generation <= previous_generation
}

pub open spec fn browser_usable_token_rule(token: &str, remaining: Option<u128>, usable: bool) -> bool {
    usable <==> (remaining matches Some(nanos) && nanos > 0)
        && cma_types::resource_access::has_non_whitespace(token@)
}

pub open spec fn browser_login_start_rule(
    remaining: Option<u128>, read_only: bool, action: BrowserLoginStart,
) -> bool {
    let live = remaining matches Some(nanos) && nanos > 0;
    let cleanup = !live && !read_only;
    &&& (action is ReadSubject) <==> live
    &&& (action is DeleteExpiredLogin) <==> cleanup
    &&& (action is Refuse) <==> !live && !cleanup
}

pub open spec fn browser_custody_token_rule<Expiry>(
    original: (&str, &str, u64), observed: (&str, &str, u64), token: &str,
    observed_token: Option<(&str, Expiry)>, selected: Option<Expiry>,
) -> bool {
    let original_identity = observed.0@ =~= original.0@ && observed.1@ =~= original.1@
        && observed.2 == original.2;
    &&& selected.is_some() <==> original_identity
        && (observed_token matches Some((current, _)) && current@ =~= token@)
    &&& selected matches Some(expiry) ==>
        (observed_token matches Some((_, original_expiry)) && expiry == original_expiry)
}

pub open spec fn browser_custody_expiry_rule(
    original: Option<u128>, observed: Option<u128>, exact: bool, accepted: bool,
) -> bool {
    accepted <==> exists|remaining: u128| observed == Some(remaining) && remaining > 0
        && (exact ==> original == Some(remaining))
}

pub open spec fn browser_final_read_rule<Proposal, Receipt>(
    proposal: Option<&Proposal>, receipt: Option<&Receipt>, joined: bool,
) -> bool {
    !joined <==> proposal is Some && receipt is None
}

pub open spec fn browser_relay_slot_rule<Slot>(
    slot: Option<Slot>, credential: Option<&str>, selected: Option<Slot>,
) -> bool {
    &&& selected.is_some() <==> slot is Some && credential is Some
    &&& selected is Some ==> selected == slot
}

pub open spec fn browser_retry_path_rule<Error>(
    cause: BrowserRetryCause, custody: Option<Result<(), Error>>, path: BrowserRetryPath,
) -> bool {
    let unchanged = custody matches Some(Ok(()));
    match path {
        BrowserRetryPath::RefuseUnchangedConsumption => cause is Consumption && unchanged,
        BrowserRetryPath::Publication { unchanged: reported } => cause is Publication && reported == unchanged,
        BrowserRetryPath::Successor => cause is Rotation || (cause is Consumption && !unchanged),
    }
}

pub open spec fn browser_retry_completion_rule<Output, Error>(
    observed: Result<Option<Output>, Error>, remaining: Option<u128>,
    completion: BrowserRetryCompletion<Output, Error>,
) -> bool {
    let live = remaining matches Some(nanos) && nanos > 0;
    match completion {
        BrowserRetryCompletion::Recovered(output) => live && observed == Ok(Some(output)),
        BrowserRetryCompletion::StoreError(error) => observed == Err(error),
        BrowserRetryCompletion::RequireSignIn => observed == Ok(None) || (observed is Ok && !live),
    }
}

pub open spec fn browser_verification_plan_rule<Output, Error>(
    observed: Result<Output, BrowserVerificationError<Error>>,
    plan: BrowserVerificationPlan<Output, Error>,
) -> bool {
    match plan {
        BrowserVerificationPlan::Verified(output) => observed == Ok(output),
        BrowserVerificationPlan::StoreError(error) => observed == Err(BrowserVerificationError::Store(error)),
        BrowserVerificationPlan::Retry { cause, counter } => {
            let rotation = cause is Rotation;
            &&& observed == Err(BrowserVerificationError::Retry(cause))
            &&& (counter@ == "cma_browser_cookie_rotation_total"@) <==> rotation
            &&& (counter@ == "cma_browser_cookie_publication_recovery_total"@) <==> !rotation
        },
    }
}

pub open spec fn browser_point_login_rule<Login, Subject>(
    login: Option<Login>, observed: Option<(Login, Option<Subject>)>,
) -> bool {
    match observed {
        Some((value, subject)) => login == Some(value) && subject is None,
        None => login is None,
    }
}

pub open spec fn browser_subject_read_rule<SubjectRequest, Subject>(
    enabled: bool, subject: SubjectRequest, joined: Option<Subject>,
    read: BrowserSubjectRead<SubjectRequest, Subject>,
) -> bool {
    match read {
        BrowserSubjectRead::UseJoined(value) => enabled && value == joined,
        BrowserSubjectRead::Lookup(address) => !enabled && address == subject,
    }
}

pub open spec fn browser_retry_receipt_rule<Request, Receipt>(
    observed: Option<(Request, Option<Receipt>)>, selected: Option<(Request, Option<Receipt>)>,
) -> bool {
    &&& selected.is_some() <==> (observed matches Some((_, Some(_))))
    &&& selected is Some ==> selected == observed
}

pub open spec fn browser_login_read_rule<Address>(
    joined: bool, address: Address, read: BrowserLoginRead<Address>,
) -> bool {
    match read {
        BrowserLoginRead::Joined(id) => joined && id == address,
        BrowserLoginRead::Point(id) => !joined && id == address,
    }
}

pub open spec fn browser_refresh_plan_rule(
    login: &str, stored: &str, read_only: bool, plan: BrowserRefreshPlan,
) -> bool {
    let same = login@ =~= stored@;
    match plan {
        BrowserRefreshPlan::RejectSubject => !same,
        BrowserRefreshPlan::VerifyCurrent => same && read_only,
        BrowserRefreshPlan::RefreshThenVerify => same && !read_only,
    }
}

pub open spec fn browser_session_release_rule<Request, Receipt>(
    verified: Option<(Request, Option<Receipt>)>, release: BrowserSessionRelease<Request, Receipt>,
) -> bool {
    match release {
        BrowserSessionRelease::Refuse => verified is None,
        BrowserSessionRelease::Request(request) => verified == Some((request, None)),
        BrowserSessionRelease::WithReceipt { request, receipt } =>
            verified == Some((request, Some(receipt))),
    }
}

pub open spec fn browser_retained_caller_rule(subject: Option<SubjectId>, caller: Option<Caller>) -> bool {
    match subject {
        None => caller is None,
        Some(original) => caller matches Some(actual) && actual.subject == original
            && cma_types::authz::grants_nothing(cma_types::authz::granted_set(&actual.authorization)),
    }
}

}

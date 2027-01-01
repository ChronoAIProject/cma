use cma_api_tools::request_rules::{
    accept_headers, access_request_refusal, admit_authenticated, authenticated_charge_answer,
    authenticated_rate_rule, authentication_refusal, bearer_prefix, capability_offset,
    checked_proposal, classify_frame, document_request_body_limit, is_document_tool_call,
    rate_admission, rate_window_live, setup_rpc, terminal_outcome, tool_discovery_sections,
    tool_request_id, tool_target, uses_tool_authentication, valid_capability_suffix,
    valid_initialize_params, valid_rpc_id, AccessErrorKind, AccessRequestRefusal, AdmissionRefusal, AuthRefusal, Frame, HeaderRefusal,
    RpcId, SetupRpc, TerminalUnsupported, ToolSection, ToolTarget,
};
use vstd::prelude::*;

verus! {
    pub fn check_document_body_budget() {
        let result = document_request_body_limit(1_048_576);
        assert(result == Some(6_307_840)); // checks document_body_budget with check_document_body_budget in document_request_limits_are_exact
        let overflowing = document_request_body_limit(usize::MAX);
        assert(overflowing.is_none());
    }

    pub fn check_frame_rule() {
        let result = classify_frame(16_385, false, false, 0, false, false);
        assert(result == Frame::TooLarge); // checks frame_rule with check_frame_rule in envelope_size_precedes_frame_refusal
        let boundary = classify_frame(16_384, false, true, 128, true, true);
        assert(boundary == Frame::Accepted);
        let too_long = classify_frame(16_384, false, true, 129, true, true);
        assert(too_long == Frame::InvalidRequest);
    }

    pub fn check_rate_admission() {
        let last = rate_admission(1_024, Some(59));
        assert(last == Some(60)); // checks rate_rule with check_rate_admission in capability_limit_preserves_rate_error
        let exhausted = rate_admission(1, Some(60));
        assert(exhausted.is_none());
        let absent = rate_admission(1_024, None);
        assert(absent.is_none());
        let new_window = rate_admission(1_023, None);
        assert(new_window == Some(1));
    }

    pub fn check_rate_window() {
        let because_live = rate_window_live(59_999_999_999);
        assert(because_live);
        let expired = rate_window_live(60_000_000_000);
        assert(!expired); // checks window_rule with check_rate_window in capability_limit_preserves_rate_error
    }

    pub fn check_capability_suffix() {
        let lower = valid_capability_suffix(&[b'f'; 64]);
        assert(lower); // checks capability_suffix_rule with check_capability_suffix in capability_rejects_noncanonical_hex
        let letters: [u8; 64] = [b'F'; 64];
        let upper = valid_capability_suffix(&letters);
        assert(letters@[0] == 70);
        assert(!upper);
    }

    pub fn check_headers() {
        let browser = accept_headers(true, false, None, false);
        assert(browser == Err(HeaderRefusal::BrowserOrigin)); // checks headers_rule with check_headers in headers_preserve_refusal_order_and_the_original_capability
        let protocol = accept_headers(false, false, None, false);
        assert(protocol == Err(HeaderRefusal::Protocol));
        let capability = accept_headers(false, true, None, false);
        assert(capability == Err(HeaderRefusal::Capability));
        let media = accept_headers(false, true, Some(7), false);
        assert(media == Err(HeaderRefusal::MediaType));
        let accepted = accept_headers(false, true, Some(7), true);
        assert(accepted == Ok(7));
    }

    pub fn check_bearer() {
        let canonical = [
            b'B', b'e', b'a', b'r', b'e', b'r', b' ', b'c', b'm', b'a', b'_', b'a', b't',
            b'_', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
            b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
            b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
            b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
            b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
        ];
        assert(canonical@.take(14) =~= bearer_prefix());
        let ghost suffix = canonical@.skip(14);
        assert forall|i: int| 0 <= i < suffix.len() implies #[trigger] suffix[i] == b'a' by {
            assert(suffix[i] == canonical@[i + 14]);
        }
        let tag = capability_offset(&canonical, false);
        assert(tag == Some(7)); // checks bearer_rule with check_bearer in headers_preserve_refusal_order_and_the_original_capability
        let duplicate = capability_offset(&canonical, true);
        assert(duplicate.is_none());
        let wrong_prefix = capability_offset(&[b'B'; 78], false);
        assert(wrong_prefix.is_none());
        let token = capability_offset(&[b'a'; 77], false);
        assert(token.is_none());
    }

    pub fn check_document_method() {
        proof! {
            reveal_strlit("tools/call");
            reveal_strlit("publish_document");
            reveal_strlit("update_document");
            reveal_strlit("describe_deliverable");
            reveal_strlit("ping");
        }
        let ordinary = is_document_tool_call("tools/call", Some("describe_deliverable"));
        assert(!ordinary); // checks document_method_rule with check_document_method in only_document_tool_calls_can_use_a_larger_envelope
        let ping = is_document_tool_call("ping", Some("publish_document"));
        assert(!ping);
        let publish = is_document_tool_call("tools/call", Some("publish_document"));
        assert(publish);
        let update = is_document_tool_call("tools/call", Some("update_document"));
        assert(update);
    }

    pub fn check_rpc_id() {
        let limit = valid_rpc_id(RpcId::Text { bytes: 128, has_control: false });
        assert(limit); // checks rpc_id_rule with check_rpc_id in rpc_ids_and_initialize_arguments_keep_their_exact_limits
        let oversized = valid_rpc_id(RpcId::Text { bytes: 129, has_control: false });
        assert(!oversized);
        let control = valid_rpc_id(RpcId::Text { bytes: 1, has_control: true });
        assert(!control);
        let other = valid_rpc_id(RpcId::Other);
        assert(!other);
    }

    pub fn check_initialize() {
        let limit = valid_initialize_params(Some(32), true, Some(128));
        assert(limit); // checks initialize_rule with check_initialize in rpc_ids_and_initialize_arguments_keep_their_exact_limits
        let version = valid_initialize_params(Some(33), true, Some(128));
        assert(!version);
        let name = valid_initialize_params(Some(32), true, Some(129));
        assert(!name);
        let capabilities = valid_initialize_params(Some(32), false, Some(128));
        assert(!capabilities);
    }

    pub fn check_tool_authentication() {
        proof! {
            reveal_strlit("tools/call");
            reveal_strlit("tools/list");
        }
        let tool = uses_tool_authentication("tools/call");
        assert(tool); // checks tool_authentication_rule with check_tool_authentication in tools_authenticate_before_charging_the_capability_window
        let list = uses_tool_authentication("tools/list");
        assert(!list);
    }

    pub fn check_terminal_outcome() {
        let missing = terminal_outcome::<u64, u16>(Err(404));
        assert(missing == Err(404)); // checks terminal_rule with check_terminal_outcome in owned_agents_receive_typed_501_without_attachment_tickets
        let authorized = terminal_outcome::<u64, u16>(Ok(7));
        assert(authorized == Ok(TerminalUnsupported));
    }

    pub fn check_proposal() {
        let malformed = checked_proposal(Err::<u64, u16>(1), |_: &u64| -> (result: bool)
            requires false
            ensures result == false
        { false });
        assert(malformed.is_none());
        let invalid = checked_proposal(Ok::<u64, u16>(3), |v: &u64| -> (result: bool)
            ensures result == (*v == 7)
        { *v == 7 });
        assert(invalid.is_none()); // checks proposal_rule with check_proposal in tool_validation_rejects_extra_authority_duplicate_services_and_bad_keys
        let valid = checked_proposal(Ok::<u64, u16>(7), |v: &u64| -> (result: bool)
            ensures result == (*v == 7)
        { *v == 7 });
        assert(valid == Some(7));
    }

    pub fn check_setup_rpc() {
        proof! {
            reveal_strlit("notifications/initialized");
            reveal_strlit("tools/list");
            reveal_strlit("ping");
        }
        let with_id = setup_rpc("notifications/initialized", Some(7u64), true, false);
        assert(with_id == SetupRpc::InvalidNotification(Some(7))); // checks setup_rpc_rule with check_setup_rpc in setup_rpc_preserves_notifications_and_list_refusals
        let notice = setup_rpc::<u64>("notifications/initialized", None, true, false);
        assert(notice == SetupRpc::Accepted);
        let cursor = setup_rpc("tools/list", Some(8u64), true, true);
        assert(cursor == SetupRpc::InvalidListCursor(8));
        let ping = setup_rpc("ping", Some(9u64), false, false);
        assert(ping == SetupRpc::Ping(9));
    }

    pub fn check_tool_request_id() {
        let missing = tool_request_id::<u64>(None);
        assert(missing.is_err());
        let supplied = tool_request_id(Some(7u64));
        assert(supplied == Ok(7)); // checks tool_request_id_rule with check_tool_request_id in rpc_refusals_preserve_null_and_echoed_ids_inside_http_success
    }

    pub fn check_authenticated_rate() {
        let refused = admit_authenticated(Err::<u16, u16>(401), || -> (r: bool)
            requires false
            ensures r == false
        { false });
        assert(refused == Err(AdmissionRefusal::Authentication(401))); // checks authenticated_rate_rule with check_authenticated_rate in tools_authenticate_before_charging_the_capability_window
        let exhausted = admit_authenticated(Ok::<u16, u16>(17), || -> (r: bool)
            ensures r == false
        { false });
        assert(exhausted == Err(AdmissionRefusal::RateLimit));
        let admitted = admit_authenticated(Ok::<u16, u16>(17), || -> (r: bool)
            ensures r == true
        { true });
        assert(admitted == Ok(17));
    }

    proof fn admit_authenticated_has_one_answer<T, E, F: FnOnce() -> bool>(
        authentication: Result<T, E>, charge: F,
        one: Result<T, AdmissionRefusal<E>>, other: Result<T, AdmissionRefusal<E>>,
    )
        requires
            authenticated_charge_answer(authentication, charge),
            authenticated_rate_rule(authentication, charge, one),
            authenticated_rate_rule(authentication, charge, other),
        ensures
            one == other,
    {
        if authentication is Ok {
            assert(charge.ensures((), one is Ok));
            assert(charge.ensures((), other is Ok));
        }
    }

    pub fn check_authentication_refusal(error: AccessErrorKind) {
        let unavailable = authentication_refusal(AccessErrorKind::Unavailable);
        assert(unavailable == AuthRefusal::Unavailable); // checks auth_refusal_rule with check_authentication_refusal in capability_authentication_preserves_temporary_and_account_standing_refusals
        let standing = authentication_refusal(AccessErrorKind::AccountDeletionInProgress);
        assert(standing == AuthRefusal::AccountDeletion);
        let forbidden = authentication_refusal(AccessErrorKind::Forbidden);
        assert(forbidden == AuthRefusal::Invalid);
        let observed = authentication_refusal(error);
        assert((observed == AuthRefusal::AccountDeletion) <==> (error == AccessErrorKind::AccountDeletionInProgress));
        assert((observed == AuthRefusal::Unavailable) <==> (error == AccessErrorKind::Unavailable));
    }

    pub fn check_access_request_refusal(error: AccessErrorKind) {
        proof! { reveal_strlit("Access request could not be confirmed; retry with the same request_key"); }
        let unavailable = access_request_refusal(AccessErrorKind::CatalogUnavailable);
        assert(unavailable == AccessRequestRefusal::CatalogUnavailable); // checks access_request_refusal_rule with check_access_request_refusal in proposal_refusals_preserve_http_and_rpc_responses
        let deletion = access_request_refusal(AccessErrorKind::AccountDeletionInProgress);
        assert(deletion == AccessRequestRefusal::AccountDeletion);
        let request_unavailable = access_request_refusal(AccessErrorKind::Unavailable);
        assert(request_unavailable matches AccessRequestRefusal::ToolError(text)
            && text@ == "Access request could not be confirmed; retry with the same request_key"@);
        let observed = access_request_refusal(error);
        assert((observed == AccessRequestRefusal::AccountDeletion) <==> (error == AccessErrorKind::AccountDeletionInProgress));
        assert((observed matches AccessRequestRefusal::ToolError(_)) <==> !matches!(error,
            AccessErrorKind::AccountDeletionInProgress | AccessErrorKind::CatalogSlugCollision
                | AccessErrorKind::CatalogUnlisted | AccessErrorKind::CatalogUnavailable));
    }

    pub fn check_tool_target(name: &str, catalog_enabled: bool) {
        proof! {
            reveal_strlit("service_catalog_search");
            reveal_strlit("publish_document");
            reveal_strlit("update_document");
            reveal_strlit("agent_key_scope_revision");
            reveal_strlit("describe_computer_recovery");
            reveal_strlit("describe_deliverable");
            reveal_strlit("guild_ask");
            reveal_strlit("Guild_ask");
        }
        let guild = tool_target("guild_ask", false);
        assert(guild == ToolTarget::GuildQuestion); // checks tool_target_rule with check_tool_target in guild_tool_dispatch_uses_one_exact_name
        let wrong_case = tool_target("Guild_ask", true);
        assert(wrong_case == ToolTarget::Unknown);
        let disabled = tool_target("service_catalog_search", false);
        assert(disabled == ToolTarget::Unknown);
        let allowed = tool_target("service_catalog_search", true);
        assert(allowed == ToolTarget::Catalog);
        let proposal = tool_target("agent_key_scope_revision", true);
        assert(proposal == ToolTarget::Proposal);
        let observed = tool_target(name, catalog_enabled);
        assert((observed == ToolTarget::Catalog) <==> (catalog_enabled && name@ == "service_catalog_search"@));
        assert((observed == ToolTarget::GuildQuestion) <==> (name@ == "guild_ask"@));
    }

    pub fn check_tool_discovery() {
        let catalog = tool_discovery_sections(false, false, false, true);
        assert(catalog@ =~= seq![None, None, None, Some(ToolSection::Catalog)]); // checks tool_discovery_rule with check_tool_discovery in discovery_appends_the_catalog_only_when_supported
        let all = tool_discovery_sections(true, true, true, true);
        assert(all@ =~= seq![Some(ToolSection::Documents), Some(ToolSection::Deliverable), Some(ToolSection::Recovery), Some(ToolSection::Catalog)]);
        let none = tool_discovery_sections(false, false, false, false);
        assert(none@ =~= seq![None, None, None, None]);
    }
}

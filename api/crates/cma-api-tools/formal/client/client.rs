use cma_api_tools::request_rules::public_base_end;
use cma_api_tools::request_rules::{agent_card_plan, interface_refusal, UnavailableInterface};
use cma_api_tools::request_rules::{availability_reason, UnavailableReason};
use cma_api_tools::request_rules::{
    installed_tool, document_call, recovery_call, proposal_reply, question_reply, question_port,
    document_failure, deliverable_failure, show_recovery_action, document_instructions,
    MissingTool, DocumentCall, RecoveryCall, ProposalStatus, QuestionOutcome, DocumentFailure,
    DeliverableFailure, RecoveryActionKind,
};
use cma_api_tools::request_rules::{
    accept_headers, access_request_refusal, admit_authenticated, advertise_guild_question, authentication_refusal, bearer_prefix, capability_offset,
    checked_proposal, classify_frame, document_request_body_limit, is_document_tool_call, is_guild_question_tool,
    rate_admission, rate_entry, rate_window_live, setup_rpc, terminal_outcome, tool_discovery_sections,
    tool_request_id, tool_target, uses_tool_authentication, valid_capability_suffix,
    valid_initialize_params, valid_rpc_id, AccessErrorKind, AccessRequestRefusal, AdmissionRefusal, AuthRefusal, Frame, HeaderRefusal,
    classify_rpc_envelope, entered_tool_slot, observed_tool_headers, platform_tool_sections,
    present_rpc_id, recovery_dispatch_seconds, retry_catalog, rpc_decode_error, tool_ingress,
    valid_catalog_key, valid_catalog_query, valid_catalog_selector, CatalogSelector, DecodedRpcId,
    GuildDiscovery, RpcDecodeFailure, RpcEnvelope, ToolHeaders, RpcId, SetupRpc, TerminalUnsupported, ToolSection, ToolTarget,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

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

    pub fn check_terminal_outcome<T, E>(read: Result<T, E>) {
        let missing = terminal_outcome::<u64, u16>(Err(404));
        assert(missing == Err(404)); // checks terminal_rule with check_terminal_outcome in terminal_router_requires_the_existing_agent_read_authority
        let authorized = terminal_outcome::<u64, u16>(Ok(7));
        assert(authorized == Ok(TerminalUnsupported));

        let observed = terminal_outcome(read);
        assert(forall |error: E| observed == Err(error) <==> read == Err(error));
        assert(observed == Ok(TerminalUnsupported) <==> read.is_ok());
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
        assert(invalid.is_none()); // checks proposal_rule with check_proposal in tool_calls_preserve_request_ids_and_admission_checks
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
        assert(supplied == Ok(7)); // checks tool_request_id_rule with check_tool_request_id in tool_calls_preserve_request_ids_and_admission_checks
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

    pub fn check_guild_target(name: &str) {
        proof! { reveal_strlit("guild_ask"); reveal_strlit("Guild_ask"); }
        let exact = is_guild_question_tool("guild_ask");
        assert(exact); // checks guild_target_rule with check_guild_target in guild_discovery_and_dispatch_use_the_exact_name
        let wrong_case = is_guild_question_tool("Guild_ask");
        assert(!wrong_case);
        let observed = is_guild_question_tool(name);
        assert(observed <==> name@ == "guild_ask"@);
    }

    pub fn check_guild_discovery(configured: bool) {
        let absent = advertise_guild_question(false);
        assert(!absent); // checks guild_discovery_rule with check_guild_discovery in guild_discovery_and_dispatch_use_the_exact_name
        let present = advertise_guild_question(true);
        assert(present);
        let observed = advertise_guild_question(configured);
        assert(observed == configured);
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

    pub fn check_observed_tool_headers() {
        proof! { reveal_strlit("2025-06-18"); reveal_strlit("application"); reveal_strlit("json"); }
        let authorization = [
            b'B', b'e', b'a', b'r', b'e', b'r', b' ', b'c', b'm', b'a', b'_', b'a', b't',
            b'_', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
            b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
            b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
            b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
            b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
        ];
        assert(authorization@.take(14) =~= bearer_prefix());
        let ghost suffix = authorization@.skip(14);
        assert forall|i: int| 0 <= i < suffix.len() implies #[trigger] suffix[i] == b'a' by {
            assert(suffix[i] == authorization@[i + 14]);
        }
        let mut headers = ToolHeaders {
            origin: false,
            protocol: Some("2025-06-18"),
            repeated_protocol: false,
            authorization: &authorization,
            repeated_authorization: false,
            media: Some(("application", "json")),
            repeated_media: false,
        };
        let accepted = observed_tool_headers(headers);
        assert(accepted == Ok(7)); // checks observed_tool_headers_rule with check_observed_tool_headers in headers_preserve_refusal_order_and_the_original_capability
        headers.repeated_protocol = true;
        let refused = observed_tool_headers(headers);
        assert(refused == Err(HeaderRefusal::Protocol));
        headers.repeated_protocol = false;
        headers.repeated_media = true;
        let refused = observed_tool_headers(headers);
        assert(refused == Err(HeaderRefusal::MediaType));
    }

    pub fn check_recovery_budget() {
        proof! {
            reveal_strlit("tools/call");
            reveal_strlit("describe_computer_recovery");
            reveal_strlit("describe_computer_recovery_extra");
        }
        let exact = recovery_dispatch_seconds("tools/call", Some("describe_computer_recovery"));
        assert(exact == Some(10)); // checks recovery_dispatch_rule with check_recovery_budget in recovery_deadline_applies_only_to_the_exact_tool_call
        let extended = recovery_dispatch_seconds("tools/call", Some("describe_computer_recovery_extra"));
        assert(extended.is_none());
    }

    pub fn check_rpc_envelope(version: &str, method: &str)
        requires version@ == "2.0"@, 1 <= method.spec_bytes().len() <= 128,
    {
        let mut frame = RpcEnvelope {
            bytes: 16_384, version, method, name: None, params_object_or_null: true, id: DecodedRpcId::Integer,
        };
        let accepted = classify_rpc_envelope(frame);
        assert(accepted == Frame::Accepted); // checks rpc_envelope_rule with check_rpc_envelope in rpc_decode_and_id_preserve_exact_wire_failures
        frame.id = DecodedRpcId::Other;
        let refused = classify_rpc_envelope(frame);
        assert(refused == Frame::InvalidRequest);
        frame.bytes = 16_385;
        let oversized = classify_rpc_envelope(frame);
        assert(oversized == Frame::TooLarge);
    }

    pub fn check_catalog_query(text: &str)
        requires
            0 < text@.len(), text.spec_bytes().len() <= 128,
            !text@[0].is_whitespace(), !text@.last().is_whitespace(),
            forall|i: int| 0 <= i < text@.len() ==> 'a' <= #[trigger] text@[i] <= 'z',
    {
        let maximum = valid_catalog_query(text, Some(20));
        assert(maximum); // checks catalog_query_rule with check_catalog_query in catalog_refuses_invalid_selectors_before_admission
        let exceeded = valid_catalog_query(text, Some(21));
        assert(!exceeded);
        let default = valid_catalog_query(text, None);
        assert(default);
    }

    pub fn check_catalog_key(full: &str, punctuation: &str)
        requires
            full.spec_bytes().len() == 128,
            forall|i: int| 0 <= i < full@.len() ==> 'a' <= #[trigger] full@[i] <= 'z',
            punctuation@ =~= seq!['a', ':', 'b'],
            punctuation.spec_bytes().len() == 3,
    {
        let maximum_slug = valid_catalog_key(full, false);
        assert(maximum_slug); // checks catalog_key_rule with check_catalog_key in catalog_selector_proof_matches_domain_validation
        let id = valid_catalog_key(punctuation, true);
        assert(id);
        let slug = valid_catalog_key(punctuation, false);
        assert(!slug);
    }

    pub fn check_catalog_selector(text: &str)
        requires
            text@ =~= seq!['a', ':', 'b'],
            text.spec_bytes().len() == 3,
    {
        let id = valid_catalog_selector(CatalogSelector::Id(text));
        assert(id); // checks catalog_selector_rule with check_catalog_selector in catalog_refuses_invalid_selectors_before_admission
        let slug = valid_catalog_selector(CatalogSelector::Slug(text));
        assert(!slug);
    }

    pub fn check_catalog_retry(error: AccessErrorKind) {
        let unavailable = retry_catalog(AccessErrorKind::Unavailable);
        assert(unavailable); // checks retry_catalog_rule with check_catalog_retry in catalog_preserves_retry_and_authentication_refusals
        let forbidden = retry_catalog(AccessErrorKind::Forbidden);
        assert(!forbidden);
        let retained = retry_catalog(error);
        assert(retained == (error is Unavailable));
    }

    pub fn check_platform_sections(docs: bool, deliverables: bool, recovery: bool, catalog: bool) {
        let ordered = platform_tool_sections(docs, deliverables, recovery, catalog, true);
        assert(ordered.1 == GuildDiscovery::Append); // checks platform_sections_rule with check_platform_sections in guild_discovery_and_dispatch_use_the_exact_name
        assert(ordered.0@ =~= seq![
            if docs { Some(ToolSection::Documents) } else { None },
            if deliverables { Some(ToolSection::Deliverable) } else { None },
            if recovery { Some(ToolSection::Recovery) } else { None },
            if catalog { Some(ToolSection::Catalog) } else { None },
        ]);
        let disabled = platform_tool_sections(false, false, false, false, false);
        assert(disabled.0@ =~= seq![None, None, None, None]);
        assert(disabled.1 == GuildDiscovery::Absent);
    }

    pub fn check_tool_ingress() {
        let limits = tool_ingress();
        assert(limits.parallel == 32 && limits.waiting == 128 && limits.queue_seconds == 2 && limits.body_seconds == 5 && limits.request_seconds == 15); // checks tool_ingress_rule with check_tool_ingress in processing_queue_refuses_at_the_original_deadline
    }

    pub fn check_entered_tool_slot(value: u32) {
        let permit = entered_tool_slot::<u32, (), ()>(Ok(Ok(value)));
        assert(permit == Some(value)); // checks entered_tool_slot_rule with check_entered_tool_slot in processing_queue_refuses_at_the_original_deadline
        let closed = entered_tool_slot::<u32, (), ()>(Ok(Err(())));
        assert(closed.is_none());
        let elapsed = entered_tool_slot::<u32, (), ()>(Err(()));
        assert(elapsed.is_none());
    }

    pub fn check_present_rpc_id(value: u32, error: u16) {
        let present = present_rpc_id::<u32, u16>(Ok(value));
        assert(present == Ok(Some(value))); // checks present_rpc_id_rule with check_present_rpc_id in rpc_decode_and_id_preserve_exact_wire_failures
        let refused = present_rpc_id::<u32, u16>(Err(error));
        assert(refused == Err(error));
        let null = present_rpc_id::<Option<u32>, ()>(Ok(None));
        assert(null == Ok(Some(None)));
    }

    pub fn check_rpc_decode_error() {
        let syntax = rpc_decode_error(RpcDecodeFailure::SyntaxOrEof);
        assert(syntax == -32700); // checks rpc_decode_error_rule with check_rpc_decode_error in rpc_decode_and_id_preserve_exact_wire_failures
        let data = rpc_decode_error(RpcDecodeFailure::DataOrIo);
        assert(data == -32600);
    }

    pub fn check_installed_tool(port: Option<u32>) {
        let missing = installed_tool::<u32>(None);
        assert(missing == Err(MissingTool)); // checks installed_tool_rule with check_installed_tool in disabled_tool_ports_refuse_before_inspecting_arguments
        let installed = installed_tool(Some(7u32));
        assert(installed == Ok(7));
        let chosen = installed_tool(port);
        assert(chosen.is_ok() == port.is_some());
        assert(chosen is Ok ==> port == Some(chosen->Ok_0));
    }

    pub fn check_document_call() {
        proof! {
            reveal_strlit("publish_document");
            reveal_strlit("update_document");
            reveal_strlit("update_document_extra");
        }
        let publish = document_call("publish_document");
        assert(publish == DocumentCall::Publish); // checks document_call_rule with check_document_call in document_tools_preserve_publication_and_revision_authority
        let update = document_call("update_document");
        assert(update == DocumentCall::Update);
        let unknown = document_call("update_document_extra");
        assert(unknown == DocumentCall::Unknown);
    }

    pub fn check_recovery_call(service: u64) {
        let missing = recovery_call::<u64>(None, None);
        assert(missing == RecoveryCall::Unknown);
        let allowed = recovery_call(Some(service), Some(0));
        assert(allowed == RecoveryCall::Check(service)); // checks recovery_call_rule with check_recovery_call in disabled_tool_ports_refuse_before_inspecting_arguments
        let invalid = recovery_call(Some(service), Some(1));
        assert(invalid == RecoveryCall::InvalidArguments);
        let wrong_shape = recovery_call(Some(service), None);
        assert(wrong_shape == RecoveryCall::InvalidArguments);
    }

    pub fn check_proposal_reply(id: u64, status: ProposalStatus) {
        let failure = proposal_reply(ProposalStatus::Failed, id);
        assert(failure.is_error && failure.successor == Some(id)); // checks proposal_reply_rule with check_proposal_reply in only_failed_proposals_offer_the_original_request_as_predecessor
        let denied = proposal_reply(ProposalStatus::Denied, id);
        assert(denied.is_error && denied.successor.is_none());
        let approved = proposal_reply(ProposalStatus::Succeeded, id);
        assert(!approved.is_error && approved.successor.is_none());
        let reply = proposal_reply(status, id);
        assert(reply.is_error == (status is Denied || status is Failed));
        assert(reply.successor == if status is Failed { Some(id) } else { None });
    }

    pub fn check_question_reply(outcome: QuestionOutcome) {
        proof! { reveal_strlit("guild_run_lost"); reveal_strlit("posted"); }
        let lost = question_reply(QuestionOutcome::Lost);
        assert(lost.is_error && lost.status@ == "guild_run_lost"@); // checks question_reply_rule with check_question_reply in guild_outcomes_preserve_current_authority_and_fixed_guidance
        let posted = question_reply(QuestionOutcome::Posted);
        assert(!posted.is_error && posted.status@ == "posted"@);
        let retained = question_reply(outcome);
        assert(retained.is_error == !(outcome is Posted));
    }

    pub fn check_question_port(port: Option<u32>) {
        let absent = question_port::<u32>(None);
        assert(absent == Err(QuestionOutcome::OutsideTurn)); // checks question_port_rule with check_question_port in guild_tool_dispatch_uses_one_exact_name
        let installed = question_port(Some(5u32));
        assert(installed == Ok(5));
        let retained = question_port(port);
        assert(retained.is_ok() == port.is_some());
        assert(retained is Ok ==> port == Some(retained->Ok_0));
    }

    pub fn check_document_failure() {
        proof! {
            reveal_strlit("Save could not be confirmed. Retry the exact same request_key and content; do not claim the document was published.");
            reveal_strlit("This Agent has no authority to update that document or is no longer active. Do not retry with another owner's document.");
        }
        let unavailable = document_failure(DocumentFailure::Unavailable);
        assert(unavailable@ == "Save could not be confirmed. Retry the exact same request_key and content; do not claim the document was published."@); // checks document_failure_rule with check_document_failure in document_tools_preserve_publication_and_revision_authority
        let denied = document_failure(DocumentFailure::NotFound);
        assert(denied@ == "This Agent has no authority to update that document or is no longer active. Do not retry with another owner's document."@);
    }

    pub fn check_deliverable_failure() {
        proof! { reveal_strlit("verification_unavailable"); reveal_strlit("not_accessible"); }
        let unavailable = deliverable_failure(DeliverableFailure::DependencyUnavailable);
        assert(unavailable.0@ == "verification_unavailable"@ && unavailable.1); // checks deliverable_failure_rule with check_deliverable_failure in delivery_refusals_keep_authority_private_and_distinguish_retry
        let missing = deliverable_failure(DeliverableFailure::CapabilityUnavailable);
        assert(missing.0@ == "verification_unavailable"@ && !missing.1);
        let denied = deliverable_failure(DeliverableFailure::Inaccessible);
        assert(denied.0@ == "not_accessible"@ && !denied.1);
    }

    pub fn check_recovery_action(action: RecoveryActionKind) {
        let recheck = show_recovery_action(RecoveryActionKind::Recheck);
        assert(!recheck); // checks recovery_action_rule with check_recovery_action in recovery_guidance_omits_only_recheck
        let owner = show_recovery_action(RecoveryActionKind::ManualReview);
        assert(owner);
        let retained = show_recovery_action(action);
        assert(retained == !(action is Recheck));
    }

    pub fn check_document_instructions(text: &str) {
        proof! { reveal_strlit(""); }
        let enabled = document_instructions(true, text);
        assert(enabled@ == text@); // checks document_instructions_rule with check_document_instructions in document_tools_preserve_publication_and_revision_authority
        let disabled = document_instructions(false, text);
        assert(disabled@.len() == 0);
    }

    pub fn check_rate_entry(started: u64, now: u64) {
        let existing = rate_entry(1024, Some((started, 59)), now);
        assert(existing == Some((started, 60))); // checks rate_entry_rule with check_rate_entry in capability_window_keeps_the_original_start_until_expiry
        let full = rate_entry(1024, None, now);
        assert(full.is_none());
        let exhausted = rate_entry(1, Some((started, 60)), now);
        assert(exhausted.is_none());
        let new = rate_entry(1023, None, now);
        assert(new == Some((now, 1)));
    }

    pub fn check_availability_reason(reason: Option<UnavailableReason>) {
        proof! { reveal_strlit("accept_timeout"); reveal_strlit("authentication_unavailable"); }
        let timeout = availability_reason(Some(UnavailableReason::AcceptTimeout));
        assert(timeout is Some && timeout->Some_0@ == "accept_timeout"@); // checks availability_reason_rule with check_availability_reason in diagnostics_keep_the_two_availability_labels
        let authentication = availability_reason(Some(UnavailableReason::AuthenticationUnavailable));
        assert(authentication is Some && authentication->Some_0@ == "authentication_unavailable"@);
        let absent = availability_reason(None);
        assert(absent.is_none());
        let observed = availability_reason(reason);
        assert(observed.is_some() == reason.is_some());
    }

    pub fn check_agent_card(base: &str, version: &str) {
        proof! {
            reveal_strlit("CMA Codex provider"); reveal_strlit("no-store");
            reveal_strlit("/api/v1/cmaeg/bindings/{binding_id}");
            reveal_strlit("/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}");
            reveal_strlit("/api/v2/responses"); reveal_strlit("bearer-agent-key");
        }
        let card = agent_card_plan(base, version);
        assert(!card.client_tools); // checks agent_card_rule with check_agent_card in discovery_and_refusal_plans_pin_the_wire_values
        assert(card.url@ == base@ && card.version@ == version@);
        assert(card.name@ == "CMA Codex provider"@ && card.cache_control@ == "no-store"@);
        assert(card.streaming && card.activity_items && card.cancel && !card.rich_input);
        assert(card.binding@ == "/api/v1/cmaeg/bindings/{binding_id}"@);
        assert(card.conversation@ == "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}"@);
        assert(card.responses@ == "/api/v2/responses"@ && card.scheme@ == "bearer-agent-key"@);
    }

    pub fn check_interface_refusal(protocol: UnavailableInterface) {
        proof! {
            reveal_strlit("a2a"); reveal_strlit("mcp"); reveal_strlit("no-store");
            reveal_strlit("interface-not-available"); reveal_strlit("interface_not_available");
            reveal_strlit("The a2a interface is not yet available.");
            reveal_strlit("The mcp interface is not yet available.");
        }
        let a2a = interface_refusal(UnavailableInterface::A2a);
        assert(a2a.status == 501 && a2a.interface@ == "a2a"@); // checks interface_refusal_rule with check_interface_refusal in discovery_and_refusal_plans_pin_the_wire_values
        assert(a2a.detail@ == "The a2a interface is not yet available."@);
        let mcp = interface_refusal(UnavailableInterface::Mcp);
        assert(mcp.status == 501 && mcp.interface@ == "mcp"@);
        assert(mcp.detail@ == "The mcp interface is not yet available."@);
        let refusal = interface_refusal(protocol);
        assert(refusal.status == 501 && refusal.cache_control@ == "no-store"@);
        assert(refusal.problem@ == "interface-not-available"@ && refusal.code@ == "interface_not_available"@);
    }

    pub fn check_public_base_end(bytes: &[u8]) {
        let input = [b'a', b'/', b'/'];
        let end = public_base_end(&input);
        assert(end == 1); // checks public_base_end_rule with check_public_base_end in public_base_end_discards_only_trailing_slashes
        let empty: [u8; 0] = [];
        let empty_end = public_base_end(&empty);
        assert(empty_end == 0);
        let arbitrary = public_base_end(bytes);
        assert(arbitrary <= bytes.len());
        assert(arbitrary > 0 ==> bytes@[arbitrary as int - 1] != b'/');
        assert(forall|i: int| arbitrary as int <= i < bytes@.len() ==> #[trigger] bytes@[i] == b'/');
    }
}

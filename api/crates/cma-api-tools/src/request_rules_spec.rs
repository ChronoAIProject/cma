verus! {
    use vstd::string::StringSliceAdditionalSpecFns;
    pub open spec fn document_body_budget(max: usize, result: Option<usize>) -> bool {
        let bytes = 6 * max as int + 16_384;
        match result {
            Some(limit) => limit as int == bytes,
            None => bytes > usize::MAX as int,
        }
    }

    pub open spec fn frame_rule(
        bytes: usize,
        document_call: bool,
        version_ok: bool,
        method_bytes: usize,
        params_ok: bool,
        id_ok: bool,
    ) -> Frame {
        let envelope_ok = document_call || bytes <= 16_384;
        let syntax_ok = version_ok && 1 <= method_bytes <= 128 && params_ok && id_ok;
        if envelope_ok && syntax_ok {
            Frame::Accepted
        } else if envelope_ok {
            Frame::InvalidRequest
        } else {
            Frame::TooLarge
        }
    }

    pub open spec fn rate_rule(active_identities: usize, used: Option<u16>, next: Option<u16>) -> bool {
        let before = used.unwrap_or(0);
        let may_enter = used.is_some() || active_identities < 1_024;
        let may_take = may_enter && before < 60;
        match next {
            Some(count) => may_take && count as int == before + 1,
            None => !may_take,
        }
    }

    pub open spec fn window_rule(elapsed_ns: u128) -> bool {
        elapsed_ns < 60_000_000_000
    }

    pub open spec fn capability_suffix_rule(bytes: Seq<u8>) -> bool {
        bytes.len() == 64 && forall|i: int| 0 <= i < bytes.len()
            ==> (48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102)
    }

    pub open spec fn bearer_prefix() -> Seq<u8> {
        seq![b'B', b'e', b'a', b'r', b'e', b'r', b' ', b'c', b'm', b'a', b'_', b'a', b't', b'_']
    }

    pub open spec fn bearer_rule(bytes: Seq<u8>, repeat: bool) -> Option<usize> {
        if !repeat && bytes.len() == 78 && bytes.take(14) == bearer_prefix()
            && capability_suffix_rule(bytes.skip(14)) {
            Some(7)
        } else {
            None
        }
    }

    pub open spec fn headers_rule(
        origin: bool,
        protocol: bool,
        capability: Option<usize>,
        json: bool,
    ) -> Result<usize, HeaderRefusal> {
        match (origin, protocol, capability, json) {
            (true, _, _, _) => Err(HeaderRefusal::BrowserOrigin),
            (false, false, _, _) => Err(HeaderRefusal::Protocol),
            (false, true, None, _) => Err(HeaderRefusal::Capability),
            (false, true, Some(_), false) => Err(HeaderRefusal::MediaType),
            (false, true, Some(offset), true) => Ok(offset),
        }
    }

    pub open spec fn observed_tool_headers_rule(headers: ToolHeaders, result: Result<usize, HeaderRefusal>) -> bool {
        let protocol = !headers.repeated_protocol && match headers.protocol {
            None => true,
            Some(value) => value@ == "2025-06-18"@,
        };
        let media = !headers.repeated_media && match headers.media {
            None => false,
            Some((kind, subtype)) => kind@ == "application"@ && subtype@ == "json"@,
        };
        let capability = bearer_rule(headers.authorization@, headers.repeated_authorization);
        result == headers_rule(headers.origin, protocol, capability, media)
    }

    pub open spec fn recovery_dispatch_rule(method: &str, name: Option<&str>) -> Option<u64> {
        if method@ == "tools/call"@ && (name matches Some(tool) && tool@ == "describe_computer_recovery"@) {
            Some(10)
        } else {
            None
        }
    }

    pub open spec fn control_scalar(scalar: char) -> bool {
        scalar <= '\u{1f}' || '\u{7f}' <= scalar <= '\u{9f}'
    }

    pub open spec fn rpc_text_id_rule(text: &str) -> bool {
        text.spec_bytes().len() <= 128
            && (forall|i: int| 0 <= i < text@.len() ==> !control_scalar(#[trigger] text@[i]))
    }

    pub open spec fn rpc_envelope_rule(envelope: RpcEnvelope) -> Frame {
        let admissible_id = match envelope.id {
            DecodedRpcId::Absent | DecodedRpcId::Integer => true,
            DecodedRpcId::Text(text) => rpc_text_id_rule(text),
            DecodedRpcId::Other => false,
        };
        frame_rule(
            envelope.bytes,
            document_method_rule(envelope.method, envelope.name),
            envelope.version@ == "2.0"@,
            envelope.method.spec_bytes().len() as usize,
            envelope.params_object_or_null,
            admissible_id,
        )
    }

    pub open spec fn catalog_unsafe_scalar(scalar: char) -> bool {
        control_scalar(scalar)
            || scalar == '\u{061c}'
            || '\u{200b}' <= scalar <= '\u{200f}'
            || '\u{2028}' <= scalar <= '\u{202e}'
            || '\u{2060}' <= scalar <= '\u{206f}'
            || scalar == '\u{feff}'
    }

    pub open spec fn catalog_query_rule(text: &str, limit: Option<usize>) -> bool {
        let content = text@;
        &&& text.spec_bytes().len() <= 128
        &&& 0 < content.len()
        &&& !content[0].is_whitespace() && !content.last().is_whitespace()
        &&& forall|i: int| 0 <= i < content.len() ==> !catalog_unsafe_scalar(#[trigger] content[i])
        &&& (limit is None || 1 <= limit->Some_0 <= 20)
    }

    pub open spec fn catalog_key_scalar(scalar: char, allow_id_punctuation: bool) -> bool {
        ('0' <= scalar <= '9' || 'A' <= scalar <= 'Z' || 'a' <= scalar <= 'z')
            || scalar == '_' || scalar == '-'
            || (allow_id_punctuation && (scalar == '.' || scalar == ':'))
    }

    pub open spec fn catalog_key_rule(text: &str, allow_id_punctuation: bool) -> bool {
        1 <= text.spec_bytes().len() <= 128
            && (forall|i: int| 0 <= i < text@.len() ==> catalog_key_scalar(#[trigger] text@[i], allow_id_punctuation))
    }

    pub open spec fn catalog_selector_rule(selector: CatalogSelector) -> bool {
        match selector {
            CatalogSelector::Query { text, limit } => catalog_query_rule(text, limit),
            CatalogSelector::Id(text) => catalog_key_rule(text, true),
            CatalogSelector::Slug(text) => catalog_key_rule(text, false),
        }
    }

    pub open spec fn retry_catalog_rule(error: AccessErrorKind) -> bool {
        error == AccessErrorKind::Unavailable
    }

    pub open spec fn document_method_rule(method: &str, name: Option<&str>) -> bool {
        method@ == "tools/call"@ && match name {
            Some(tool) => tool@ == "publish_document"@ || tool@ == "update_document"@,
            None => false,
        }
    }

    pub open spec fn rpc_id_rule(id: RpcId) -> bool {
        match id {
            RpcId::Absent | RpcId::Integer => true,
            RpcId::Text { bytes, has_control } => bytes <= 128 && !has_control,
            RpcId::Other => false,
        }
    }

    pub open spec fn initialize_rule(
        version_bytes: Option<usize>, capabilities: bool, name_bytes: Option<usize>,
    ) -> bool {
        capabilities && 1 <= version_bytes.unwrap_or(0) <= 32
            && 1 <= name_bytes.unwrap_or(0) <= 128
    }

    pub open spec fn tool_authentication_rule(method: &str) -> bool {
        method@ == "tools/call"@
    }

    pub open spec fn tool_request_id_rule<T>(
        id: Option<T>, result: Result<T, MissingToolRequestId>,
    ) -> bool {
        match result {
            Ok(echo) => id == Some(echo),
            Err(_) => id.is_none(),
        }
    }

    pub open spec fn authenticated_rate_rule<T, E>(
        authentication: Result<T, E>,
        admitted: bool,
    ) -> Result<T, AdmissionRefusal<E>> {
        match (authentication, admitted) {
            (Err(error), _) => Err(AdmissionRefusal::Authentication(error)),
            (Ok(requester), true) => Ok(requester),
            (Ok(_), false) => Err(AdmissionRefusal::RateLimit),
        }
    }

    pub open spec fn terminal_rule<T, E>(read: Result<T, E>) -> Result<TerminalUnsupported, E> {
        match read {
            Err(error) => Err(error),
            Ok(_) => Ok(TerminalUnsupported),
        }
    }

    #[verifier::prophetic]
    pub open spec fn proposal_rule<T, E, F: FnOnce(&T) -> bool>(
        decoded: Result<T, E>, validate: F, result: Option<T>,
    ) -> bool {
        match decoded {
            Ok(proposal) => exists |valid: bool|
                #[trigger] validate.ensures((&proposal,), valid)
                && result == if valid { Some(proposal) } else { None },
            Err(_) => result.is_none(),
        }
    }

    pub open spec fn setup_rpc_rule<T>(
        method: &str, id: Option<T>, notification_params: bool, list_cursor: bool,
    ) -> SetupRpc<T> {
        if method@ == "notifications/initialized"@ {
            if id.is_none() && notification_params {
                SetupRpc::Accepted
            } else {
                SetupRpc::InvalidNotification(id)
            }
        } else {
            match id {
                None => SetupRpc::Accepted,
                Some(id) if method@ == "initialize"@ => SetupRpc::Initialize(id),
                Some(id) if method@ == "ping"@ => SetupRpc::Ping(id),
                Some(id) if method@ == "tools/list"@ && !list_cursor => SetupRpc::List(id),
                Some(id) if method@ == "tools/list"@ => SetupRpc::InvalidListCursor(id),
                Some(id) => SetupRpc::UnknownMethod(id),
            }
        }
    }

    pub open spec fn auth_refusal_rule(error: AccessErrorKind, result: AuthRefusal) -> bool {
        match result {
            AuthRefusal::AccountDeletion => error == AccessErrorKind::AccountDeletionInProgress,
            AuthRefusal::Unavailable => error == AccessErrorKind::Unavailable,
            AuthRefusal::Invalid => error != AccessErrorKind::AccountDeletionInProgress
                && error != AccessErrorKind::Unavailable,
        }
    }

    pub open spec fn access_request_refusal_rule(
        error: AccessErrorKind, result: AccessRequestRefusal,
    ) -> bool {
        match result {
            AccessRequestRefusal::AccountDeletion => error == AccessErrorKind::AccountDeletionInProgress,
            AccessRequestRefusal::CatalogSlugCollision => error == AccessErrorKind::CatalogSlugCollision,
            AccessRequestRefusal::CatalogUnlisted => error == AccessErrorKind::CatalogUnlisted,
            AccessRequestRefusal::CatalogUnavailable => error == AccessErrorKind::CatalogUnavailable,
            AccessRequestRefusal::ToolError(message) =>
                (error == AccessErrorKind::Conflict
                    && message@ == "This request key or retry predecessor is already bound to another attempt. Reuse the exact original proposal to observe it. After a failed result, use its next_request with a new request_key and retry_of; never change an existing key's services or reason."@)
                || (error == AccessErrorKind::Invalid && message@ == "The access request is invalid"@)
                || (matches!(error, AccessErrorKind::NotFound | AccessErrorKind::Forbidden)
                    && message@ == "This Agent can no longer request access"@)
                || (matches!(error, AccessErrorKind::OwnerAuthorityRequired
                        | AccessErrorKind::ServiceConnectionRequired | AccessErrorKind::StaleGithubApproval)
                    && message@ == "The owner must authorize the requested service and backing resources"@)
                || (error == AccessErrorKind::CatalogChanged
                    && message@ == "The service listing changed. Verify the listing before requesting access."@)
                || (error == AccessErrorKind::Unavailable
                    && message@ == "Access request could not be confirmed; retry with the same request_key"@),
        }
    }

    pub open spec fn guild_target_rule(name: &str) -> bool {
        name@ == "guild_ask"@
    }

    pub open spec fn guild_discovery_rule(configured: bool) -> bool {
        configured
    }

    pub open spec fn tool_target_rule(name: &str, catalog_enabled: bool) -> ToolTarget {
        if name@ == "publish_document"@ || name@ == "update_document"@ {
            ToolTarget::Document
        } else if name@ == "describe_deliverable"@ {
            ToolTarget::Deliverable
        } else if name@ == "describe_computer_recovery"@ {
            ToolTarget::Recovery
        } else if name@ == "agent_key_scope_revision"@ {
            ToolTarget::Proposal
        } else if catalog_enabled && name@ == "service_catalog_search"@ {
            ToolTarget::Catalog
        } else if name@ == "guild_ask"@ {
            ToolTarget::GuildQuestion
        } else {
            ToolTarget::Unknown
        }
    }

    pub open spec fn tool_discovery_rule(
        docs: bool, deliverable: bool, recovery: bool, catalog: bool,
        result: Seq<Option<ToolSection>>,
    ) -> bool {
        result =~= seq![
            if docs { Some(ToolSection::Documents) } else { None },
            if deliverable { Some(ToolSection::Deliverable) } else { None },
            if recovery { Some(ToolSection::Recovery) } else { None },
            if catalog { Some(ToolSection::Catalog) } else { None },
        ]
    }

    pub open spec fn platform_sections_rule(
        docs: bool, deliverable: bool, recovery: bool, catalog: bool, questions: bool,
        result: ([Option<ToolSection>; 4], GuildDiscovery),
    ) -> bool {
        tool_discovery_rule(docs, deliverable, recovery, catalog, result.0@)
            && result.1 == guild_discovery_slot(questions)
    }

    pub open spec fn guild_discovery_slot(questions: bool) -> GuildDiscovery {
        if questions { GuildDiscovery::Append } else { GuildDiscovery::Absent }
    }

    pub open spec fn tool_ingress_rule(limits: ToolIngress) -> bool {
        limits.parallel == 32 && limits.waiting == 128
            && limits.queue_seconds == 2 && limits.body_seconds == 5
            && limits.request_seconds == 15
    }

    pub open spec fn entered_tool_slot_rule<T, E, F>(acquired: Result<Result<T, E>, F>) -> Option<T> {
        if acquired is Ok && acquired->Ok_0 is Ok { Some(acquired->Ok_0->Ok_0) } else { None }
    }

    pub open spec fn present_rpc_id_rule<T, E>(decoded: Result<T, E>) -> Result<Option<T>, E> {
        if decoded is Err { Err(decoded->Err_0) } else { Ok(Some(decoded->Ok_0)) }
    }

    pub open spec fn rpc_decode_error_rule(failure: RpcDecodeFailure, code: i32) -> bool {
        (failure is SyntaxOrEof && code == -32700) || (failure is DataOrIo && code == -32600)
    }

    pub open spec fn installed_tool_rule<T>(port: Option<T>, result: Result<T, MissingTool>) -> bool {
        match result {
            Ok(service) => port == Some(service),
            Err(error) => port is None && error == MissingTool,
        }
    }

    pub open spec fn document_call_rule(name: &str) -> DocumentCall {
        match name@ {
            value if value == "publish_document"@ => DocumentCall::Publish,
            value if value == "update_document"@ => DocumentCall::Update,
            _ => DocumentCall::Unknown,
        }
    }


    pub open spec fn recovery_call_rule<T>(port: Option<T>, members: Option<usize>, result: RecoveryCall<T>) -> bool {
        match result {
            RecoveryCall::Unknown => port is None,
            RecoveryCall::InvalidArguments => port is Some && members != Some(0),
            RecoveryCall::Check(service) => port == Some(service) && members == Some(0),
        }
    }

    pub open spec fn proposal_reply_rule<T>(status: ProposalStatus, id: T, reply: ProposalReply<T>) -> bool {
        &&& (reply.is_error <==> status is Denied || status is Failed)
        &&& reply.successor == if status is Failed { Some(id) } else { None }
        &&& match status {
            ProposalStatus::Pending => reply.guidance@ == "The request awaits owner approval. Reusing its key only observes this attempt; wait for CMA confirmation before using the service."@,
            ProposalStatus::Connecting | ProposalStatus::Applying => reply.guidance@ == "The approved request is still being applied. Reuse this request key to observe it; do not create another attempt or use the service before CMA confirms success."@,
            ProposalStatus::Succeeded => reply.guidance@ == "CMA confirmed this access update. Continue the original task in this conversation without creating another access request."@,
            ProposalStatus::Denied => reply.guidance@ == "The owner denied this request. Its outcome is permanent for this key. Do not automatically resubmit or infer approval."@,
            ProposalStatus::Failed => reply.guidance@ == "This attempt failed; reusing its request_key returns the same failure and does not restart it. If the owner asks to try again, submit next_request as a new pending attempt. If your tool schema supports retry_of, also pass next_request_retry_of as retry_of; otherwise the three-field next_request works with the original cached schema, without restarting the conversation. The failed record remains unchanged and fresh owner approval is required. Do not retry the service until CMA confirms the new access update."@,
        }
    }

    pub open spec fn question_reply_rule(outcome: QuestionOutcome, result: QuestionReply) -> bool {
        &&& (result.is_error <==> outcome != QuestionOutcome::Posted)
        &&& match outcome {
            QuestionOutcome::Posted => result.status@ == "posted"@ && result.guidance@ == "Question posted. End this turn now. CMA will wait for the answer."@,
            QuestionOutcome::OutsideTurn => result.status@ == "guild_turn_required"@ && result.guidance@ == "guild_ask requires the current Guild task turn."@,
            QuestionOutcome::GrantEnded => result.status@ == "guild_grant_ended"@ && result.guidance@ == "Permission to ask has ended. Stop work."@,
            QuestionOutcome::Invalid => result.status@ == "guild_question_invalid"@ && result.guidance@ == "Provide one nonempty question of at most 4096 UTF-8 bytes."@,
            QuestionOutcome::Conflict => result.status@ == "guild_question_conflict"@ && result.guidance@ == "This turn already requested a different question. End the turn."@,
            QuestionOutcome::Lost => result.status@ == "guild_run_lost"@ && result.guidance@ == "This run no longer holds the ticket. Stop work."@,
            QuestionOutcome::Limit => result.status@ == "guild_question_limit"@ && result.guidance@ == "Guild refused the question at its limit. End the turn."@,
            QuestionOutcome::Refused => result.status@ == "guild_question_refused"@ && result.guidance@ == "The question could not be posted. End the turn."@,
            QuestionOutcome::Screen => result.status@ == "guild_question_withheld"@ && result.guidance@ == "The question could not be screened. End the turn."@,
            QuestionOutcome::Pending => result.status@ == "guild_question_pending"@ && result.guidance@ == "Delivery is unconfirmed. End this turn and let CMA check it."@,
            QuestionOutcome::Unavailable => result.status@ == "guild_question_unavailable"@ && result.guidance@ == "Delivery is unknown. Retry only the identical call."@,
        }
    }

    pub open spec fn question_port_rule<T>(port: Option<T>) -> Result<T, QuestionOutcome> {
        if port is None { Err(QuestionOutcome::OutsideTurn) } else { Ok(port->Some_0) }
    }

    pub open spec fn document_failure_rule(error: DocumentFailure) -> Seq<char> {
        match error {
            DocumentFailure::Unavailable => "Save could not be confirmed. Retry the exact same request_key and content; do not claim the document was published."@,
            DocumentFailure::Conflict => "The document changed. Preserve the owner's newer edits; do not overwrite with an old revision."@,
            DocumentFailure::NotFound => "This Agent has no authority to update that document or is no longer active. Do not retry with another owner's document."@,
            DocumentFailure::Other => "The document was not saved. Check its size, request key, title and Markdown."@,
        }
    }

    pub open spec fn deliverable_failure_rule(
        error: DeliverableFailure, result: (&str, bool, &str),
    ) -> bool {
        match error {
            DeliverableFailure::Inaccessible => result.0@ == "not_accessible"@ && result.1 == false && result.2@ == "The resource is not accessible to this Agent. Check the exact resource and the current Agent authority; do not probe other resources."@,
            DeliverableFailure::DependencyUnavailable => result.0@ == "verification_unavailable"@ && result.1 == true && result.2@ == "A verification dependency is temporarily unavailable. Wait before retrying the same resource with current authority."@,
            DeliverableFailure::VerificationFailed => result.0@ == "verification_failed"@ && result.1 == false && result.2@ == "The resource could not be safely verified. Seek support with this reason code; do not include private paths, content or credentials."@,
            DeliverableFailure::Invalid => result.0@ == "invalid_resource"@ && result.1 == false && result.2@ == "Check the resource kind, exact file path (relative to your working directory or the Sandbox home) or published Agent artifact ID. The request or its verification data is invalid. Document references come from publish_document or update_document receipts."@,
            DeliverableFailure::TooLarge => result.0@ == "too_large"@ && result.1 == false && result.2@ == "The file exceeds the 32 MiB verification limit. Produce a smaller file and verify its exact path."@,
            DeliverableFailure::Changed => result.0@ == "resource_changed"@ && result.1 == false && result.2@ == "The file bytes or runtime identity changed during verification. Once stable, verify the intended file again and use only the newly returned marker."@,
            DeliverableFailure::NotReady => result.0@ == "runtime_not_ready"@ && result.1 == true && result.2@ == "Wait until this Agent's runtime is ready before retrying the same resource."@,
            DeliverableFailure::RuntimeUnavailable => result.0@ == "runtime_unavailable"@ && result.1 == true && result.2@ == "The runtime file operation is temporarily unavailable. Wait before retrying the same resource."@,
            DeliverableFailure::Busy => result.0@ == "runtime_busy"@ && result.1 == true && result.2@ == "The runtime has no available request capacity. Wait before retrying the same resource."@,
            DeliverableFailure::Unsupported => result.0@ == "runtime_unsupported"@ && result.1 == false && result.2@ == "This runtime does not support the required file operation. Repeating the request cannot add that capability."@,
            DeliverableFailure::CapabilityUnavailable => result.0@ == "verification_unavailable"@ && result.1 == false && result.2@ == "The required verification capability is unavailable. Check service availability and configuration before trying again."@,
        }
    }

    pub open spec fn recovery_action_rule(action: RecoveryActionKind) -> bool {
        action is OpenScreen || action is EnableBrowser || action is TakeControl || action is ManualReview
    }

    pub open spec fn document_instructions_rule(installed: bool, text: &str) -> Seq<char> {
        if installed { text@ } else { ""@ }
    }

    pub open spec fn rate_entry_rule<T>(
        active: usize, previous: Option<(T, u16)>, now: T, result: Option<(T, u16)>,
    ) -> bool {
        let used = if previous is Some { Some(previous->Some_0.1) } else { None };
        match result {
            None => rate_rule(active, used, None),
            Some((start, next)) => rate_rule(active, used, Some(next))
                && start == if previous is Some { previous->Some_0.0 } else { now },
        }
    }

    pub open spec fn availability_reason_rule(
        reason: Option<UnavailableReason>, result: Option<&str>,
    ) -> bool {
        match reason {
            None => result is None,
            Some(UnavailableReason::AcceptTimeout) => {
                result is Some && result->Some_0@ == "accept_timeout"@
            },
            Some(UnavailableReason::AuthenticationUnavailable) => {
                result is Some && result->Some_0@ == "authentication_unavailable"@
            },
        }
    }

    pub open spec fn agent_card_rule(base: &str, version: &str, card: AgentCard) -> bool {
        &&& card.url@ == base@
        &&& card.version@ == version@
        &&& card.name@ == "CMA Codex provider"@
        &&& card.cache_control@ == "no-store"@
        &&& card.streaming && card.activity_items && card.cancel
        &&& !card.client_tools && !card.rich_input
        &&& card.binding@ == "/api/v1/cmaeg/bindings/{binding_id}"@
        &&& card.conversation@ == "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}"@
        &&& card.responses@ == "/api/v2/responses"@
        &&& card.scheme@ == "bearer-agent-key"@
    }

    pub open spec fn interface_refusal_rule(interface: UnavailableInterface, refusal: InterfaceRefusal) -> bool {
        &&& refusal.status == 501
        &&& refusal.problem@ == "interface-not-available"@
        &&& refusal.code@ == "interface_not_available"@
        &&& refusal.cache_control@ == "no-store"@
        &&& (interface is A2a ==> refusal.interface@ == "a2a"@
            && refusal.detail@ == "The a2a interface is not yet available."@)
        &&& (interface is Mcp ==> refusal.interface@ == "mcp"@
            && refusal.detail@ == "The mcp interface is not yet available."@)
    }

    pub open spec fn public_base_end_rule(bytes: Seq<u8>, end: int) -> bool {
        &&& 0 <= end <= bytes.len()
        &&& (end > 0 ==> bytes[end - 1] != b'/')
        &&& forall|i: int| end <= i < bytes.len() ==> #[trigger] bytes[i] == b'/'
    }
}

verus! {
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

    #[verifier::prophetic]
    pub open spec fn authenticated_charge_answer<T, E, F: FnOnce() -> bool>(
        authentication: Result<T, E>, charge: F,
    ) -> bool {
        authentication is Ok ==> {
            &&& charge.requires(())
            &&& forall |one: bool, other: bool|
                #[trigger] charge.ensures((), one) && #[trigger] charge.ensures((), other)
                    ==> one == other
        }
    }

    #[verifier::prophetic]
    pub open spec fn authenticated_rate_rule<T, E, F: FnOnce() -> bool>(
        authentication: Result<T, E>, charge: F, result: Result<T, AdmissionRefusal<E>>,
    ) -> bool {
        match authentication {
            Err(error) => result == Err(AdmissionRefusal::Authentication(error)),
            Ok(requester) => {
                &&& charge.ensures((), result is Ok)
                &&& result == if result is Ok {
                    Ok(requester)
                } else {
                    Err(AdmissionRefusal::RateLimit)
                }
            }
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
}

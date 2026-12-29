#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const ENVELOPE_LIMIT: usize = 16 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CATALOG_TOOL: &str = "service_catalog_search";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RECOVERY_TOOL: &str = "describe_computer_recovery";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DELIVERABLE_TOOL: &str = "describe_deliverable";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PROPOSAL_TOOL: &str = "agent_key_scope_revision";

#[cfg(verus_keep_ghost)]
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

    pub open spec fn terminal_rule<E>(read: Result<(), E>) -> Result<TerminalUnsupported, E> {
        match read {
            Err(error) => Err(error),
            Ok(()) => Ok(TerminalUnsupported),
        }
    }

    pub open spec fn auth_refusal_rule(standing: bool, service_unavailable: bool) -> AuthRefusal {
        match (standing, service_unavailable) {
            (true, _) => AuthRefusal::AccountDeletion,
            (false, true) => AuthRefusal::Unavailable,
            (false, false) => AuthRefusal::Invalid,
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
        } else {
            ToolTarget::Unknown
        }
    }

    pub open spec fn tool_discovery_rule(
        docs: bool, deliverable: bool, recovery: bool, catalog: bool,
    ) -> Seq<Option<ToolSection>> {
        seq![
            if docs { Some(ToolSection::Documents) } else { None },
            if deliverable { Some(ToolSection::Deliverable) } else { None },
            if recovery { Some(ToolSection::Recovery) } else { None },
            if catalog { Some(ToolSection::Catalog) } else { None },
        ]
    }
}

/// Reserve six JSON bytes per document byte and a 16 KiB envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures document_body_budget(max_document_bytes, result)
))]
pub const fn document_request_body_limit(max_document_bytes: usize) -> Option<usize> {
    let bytes = 6 * max_document_bytes as u128 + ENVELOPE_LIMIT as u128;
    if bytes > usize::MAX as u128 {
        None
    } else {
        Some(bytes as usize)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    Accepted,
    TooLarge,
    InvalidRequest,
}

/// An oversized ordinary envelope takes precedence over a malformed frame.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == frame_rule(bytes, document_call, version_ok, method_bytes, params_ok, id_ok)
))]
pub fn classify_frame(
    bytes: usize,
    document_call: bool,
    version_ok: bool,
    method_bytes: usize,
    params_ok: bool,
    id_ok: bool,
) -> Frame {
    if !document_call && bytes > ENVELOPE_LIMIT {
        return Frame::TooLarge;
    }
    if !version_ok || method_bytes == 0 || method_bytes > 128 || !params_ok || !id_ok {
        return Frame::InvalidRequest;
    }
    Frame::Accepted
}

// Rule — Consume one slot in an existing window or open one when there is free identity capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rate_rule(active_identities, used, result)))]
pub fn rate_admission(active_identities: usize, used: Option<u16>) -> Option<u16> {
    if used.is_none() && active_identities >= 1024 {
        return None;
    }
    let used = used.unwrap_or(0);
    if used >= 60 {
        return None;
    }
    Some(used + 1)
}

// Rule — Keep rate windows strictly younger than sixty seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == window_rule(elapsed_ns)))]
pub fn rate_window_live(elapsed_ns: u128) -> bool {
    elapsed_ns < 60_000_000_000
}

// Rule — Read exactly 64 lowercase hex digits as the suffix of an Agent Tools capability.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == capability_suffix_rule(bytes@)))]
pub fn valid_capability_suffix(bytes: &[u8]) -> bool {
    if bytes.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= bytes.len() == 64,
            forall|i: int| 0 <= i < index
                ==> (48 <= #[trigger] bytes@[i] <= 57 || 97 <= bytes@[i] <= 102),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Select the original token after the case-sensitive Bearer scheme in a single header.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == bearer_rule(bytes@, repeat)))]
pub fn capability_offset(bytes: &[u8], repeat: bool) -> Option<usize> {
    let prefix = [
        b'B', b'e', b'a', b'r', b'e', b'r', b' ', b'c', b'm', b'a', b'_', b'a', b't', b'_',
    ];
    if repeat || bytes.len() != prefix.len() + 64 {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            prefix@ =~= bearer_prefix(),
            index <= prefix.len() == 14,
            bytes.len() == 78,
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] == prefix@[i],
        decreases prefix.len() - index
    ))]
    while index < prefix.len() {
        if bytes[index] != prefix[index] {
            return None;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! { assert(bytes@.take(14) =~= prefix@); }
    if valid_capability_suffix(bytes.split_at(index).1) {
        Some(7)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HeaderRefusal {
    BrowserOrigin,
    Protocol,
    Capability,
    MediaType,
}

// Rule — Refuse an origin, protocol version, missing capability, or media type in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == headers_rule(origin, protocol, capability, json)
))]
pub fn accept_headers(
    origin: bool,
    protocol: bool,
    capability: Option<usize>,
    json: bool,
) -> Result<usize, HeaderRefusal> {
    if origin {
        return Err(HeaderRefusal::BrowserOrigin);
    }
    if !protocol {
        return Err(HeaderRefusal::Protocol);
    }
    let Some(capability) = capability else {
        return Err(HeaderRefusal::Capability);
    };
    if !json {
        return Err(HeaderRefusal::MediaType);
    }
    Ok(capability)
}

// Rule — Only document publication and update can use the document-sized request body.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == document_method_rule(method, name)))]
pub fn is_document_tool_call(method: &str, name: Option<&str>) -> bool {
    if method != "tools/call" {
        return false;
    }
    match name {
        Some(name) => name == "publish_document" || name == "update_document",
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RpcId {
    Absent,
    Integer,
    Text { bytes: usize, has_control: bool },
    Other,
}

// Rule — Accept absent IDs, integer IDs, and control-free text IDs of at most 128 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == rpc_id_rule(id)))]
pub fn valid_rpc_id(id: RpcId) -> bool {
    match id {
        RpcId::Absent | RpcId::Integer => true,
        RpcId::Text { bytes, has_control } => !has_control && bytes <= 128,
        RpcId::Other => false,
    }
}

// Rule — Initialize requires a capabilities object, a 1–32 byte version, and a 1–128 byte client name.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == initialize_rule(version_bytes, capabilities, name_bytes)
))]
pub fn valid_initialize_params(
    version_bytes: Option<usize>,
    capabilities: bool,
    name_bytes: Option<usize>,
) -> bool {
    let (Some(version), Some(name)) = (version_bytes, name_bytes) else {
        return false;
    };
    if version == 0 || version > 32 || name == 0 || name > 128 {
        return false;
    }
    capabilities
}

// Rule — A tools/call request requires Agent authority. Other methods use setup authentication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == tool_authentication_rule(method)))]
pub fn uses_tool_authentication(method: &str) -> bool {
    method == "tools/call"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdmissionRefusal<E> {
    Authentication(E),
    RateLimit,
}

// Rule — A refused credential does not charge the rate window. A charged request keeps the original requester or gets the rate refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires authentication.is_ok() ==> charge.requires(()),
    ensures
        authentication.is_ok() ==> charge.ensures((), result.is_ok()),
        result == authenticated_rate_rule(authentication, result.is_ok())
))]
pub fn admit_authenticated<T, E>(
    authentication: Result<T, E>,
    charge: impl FnOnce() -> bool,
) -> Result<T, AdmissionRefusal<E>> {
    let requester = match authentication {
        Ok(requester) => requester,
        Err(error) => return Err(AdmissionRefusal::Authentication(error)),
    };
    if charge() {
        Ok(requester)
    } else {
        Err(AdmissionRefusal::RateLimit)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct TerminalUnsupported;

// Rule — Preserve the authorized read failure and issue a capability refusal only after a successful read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == terminal_rule(read)))]
pub fn terminal_outcome<E>(read: Result<(), E>) -> Result<TerminalUnsupported, E> {
    match read {
        Ok(()) => Ok(TerminalUnsupported),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AuthRefusal {
    AccountDeletion,
    Unavailable,
    Invalid,
}

// Rule — Preserve account deletion and temporary authentication failures as distinct wire refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == auth_refusal_rule(standing, service_unavailable)))]
pub fn authentication_refusal(standing: bool, service_unavailable: bool) -> AuthRefusal {
    if standing {
        return AuthRefusal::AccountDeletion;
    }
    if service_unavailable {
        return AuthRefusal::Unavailable;
    }
    AuthRefusal::Invalid
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ToolTarget {
    Document,
    Deliverable,
    Recovery,
    Proposal,
    Catalog,
    Unknown,
}

// Rule — Dispatch only named tools and require catalog support before sending a catalog lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == tool_target_rule(name, catalog_enabled)))]
pub fn tool_target(name: &str, catalog_enabled: bool) -> ToolTarget {
    if is_document_tool_call("tools/call", Some(name)) {
        return ToolTarget::Document;
    }
    if catalog_enabled && name == CATALOG_TOOL {
        return ToolTarget::Catalog;
    }
    if name == PROPOSAL_TOOL {
        return ToolTarget::Proposal;
    }
    if name == RECOVERY_TOOL {
        return ToolTarget::Recovery;
    }
    if name == DELIVERABLE_TOOL {
        return ToolTarget::Deliverable;
    }
    ToolTarget::Unknown
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ToolSection {
    Documents,
    Deliverable,
    Recovery,
    Catalog,
}

// Rule — Discovery appends the enabled document, deliverable, recovery and catalog tools in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result@ == tool_discovery_rule(docs, deliverable, recovery, catalog)))]
pub fn tool_discovery_sections(
    docs: bool,
    deliverable: bool,
    recovery: bool,
    catalog: bool,
) -> [Option<ToolSection>; 4] {
    let mut sections = [None, None, None, None];
    if docs {
        sections[0] = Some(ToolSection::Documents);
    }
    if deliverable {
        sections[1] = Some(ToolSection::Deliverable);
    }
    if recovery {
        sections[2] = Some(ToolSection::Recovery);
    }
    if catalog {
        sections[3] = Some(ToolSection::Catalog);
    }
    sections
}

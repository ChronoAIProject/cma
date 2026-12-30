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
include!("request_rules_spec.rs");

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
            bearer_prefix().len() == 14,
            bytes@.take(index as int) =~= bearer_prefix().take(index as int),
            index == 14 ==> bytes@.take(14) =~= bearer_prefix(),
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] == prefix@[i],
        decreases prefix.len() - index
    ))]
    while index < prefix.len() {
        if bytes[index] != prefix[index] {
            return None;
        }
        index += 1;
    }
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
#[derive(Debug, PartialEq, Eq)]
pub struct MissingToolRequestId;

// Rule — A tool call keeps its exact request ID, and an absent ID refuses the call.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tool_request_id_rule(id, result)))]
pub fn tool_request_id<T>(id: Option<T>) -> Result<T, MissingToolRequestId> {
    id.ok_or(MissingToolRequestId)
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
        result == authenticated_rate_rule(authentication, result.is_ok()),
        authentication.is_ok() ==> charge.ensures((), result.is_ok())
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
pub fn terminal_outcome<T, E>(read: Result<T, E>) -> Result<TerminalUnsupported, E> {
    match read {
        Ok(_) => Ok(TerminalUnsupported),
        Err(error) => Err(error),
    }
}

// Rule — Validate only a decoded access proposal. A refusal never sends a proposal to admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires match decoded {
        Ok(proposal) => validate.requires((&proposal,)),
        Err(_) => decoded.is_err(),
    },
    ensures proposal_rule(decoded, validate, result)
))]
pub fn checked_proposal<T, E>(
    decoded: Result<T, E>,
    validate: impl FnOnce(&T) -> bool,
) -> Option<T> {
    let proposal = decoded.ok()?;
    if validate(&proposal) {
        Some(proposal)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SetupRpc<T> {
    Accepted,
    InvalidNotification(Option<T>),
    Initialize(T),
    Ping(T),
    List(T),
    InvalidListCursor(T),
    UnknownMethod(T),
}

// Rule — A setup notification requires absent ID and object-or-null parameters. A request keeps its original ID in the selected response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == setup_rpc_rule(method, id, notification_params, list_cursor)))]
pub fn setup_rpc<T>(
    method: &str,
    id: Option<T>,
    notification_params: bool,
    list_cursor: bool,
) -> SetupRpc<T> {
    if method == "notifications/initialized" {
        if !notification_params || id.is_some() {
            return SetupRpc::InvalidNotification(id);
        }
        return SetupRpc::Accepted;
    }
    let Some(id) = id else {
        return SetupRpc::Accepted;
    };
    if method == "initialize" {
        SetupRpc::Initialize(id)
    } else if method == "ping" {
        SetupRpc::Ping(id)
    } else if method == "tools/list" {
        if list_cursor {
            SetupRpc::InvalidListCursor(id)
        } else {
            SetupRpc::List(id)
        }
    } else {
        SetupRpc::UnknownMethod(id)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AuthRefusal {
    AccountDeletion,
    Unavailable,
    Invalid,
}

/// The error kind reported by the Agent Access port.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessErrorKind {
    AccountDeletionInProgress,
    NotFound,
    Forbidden,
    OwnerAuthorityRequired,
    ServiceConnectionRequired,
    Invalid,
    Conflict,
    StaleGithubApproval,
    CatalogUnlisted,
    CatalogChanged,
    CatalogSlugCollision,
    CatalogUnavailable,
    Unavailable,
}

// Rule — Preserve account deletion and temporary authentication failures as distinct wire refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures auth_refusal_rule(error, result)))]
pub fn authentication_refusal(error: AccessErrorKind) -> AuthRefusal {
    match error {
        AccessErrorKind::AccountDeletionInProgress => AuthRefusal::AccountDeletion,
        AccessErrorKind::Unavailable => AuthRefusal::Unavailable,
        _ => AuthRefusal::Invalid,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AccessRequestRefusal {
    AccountDeletion,
    CatalogSlugCollision,
    CatalogUnlisted,
    CatalogUnavailable,
    ToolError(&'static str),
}

// Rule — A proposal refusal selects the account problem, structured catalog result, or exact tool guidance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_request_refusal_rule(error, result)))]
pub fn access_request_refusal(error: AccessErrorKind) -> AccessRequestRefusal {
    use AccessErrorKind as Error;
    use AccessRequestRefusal as Refusal;

    match error {
        Error::AccountDeletionInProgress => Refusal::AccountDeletion,
        Error::CatalogSlugCollision => Refusal::CatalogSlugCollision,
        Error::CatalogUnlisted => Refusal::CatalogUnlisted,
        Error::CatalogUnavailable => Refusal::CatalogUnavailable,
        Error::Conflict => Refusal::ToolError(
            "This request key or retry predecessor is already bound to another attempt. Reuse the exact original proposal to observe it. After a failed result, use its next_request with a new request_key and retry_of; never change an existing key's services or reason.",
        ),
        Error::Invalid => Refusal::ToolError("The access request is invalid"),
        Error::NotFound | Error::Forbidden => {
            Refusal::ToolError("This Agent can no longer request access")
        }
        Error::OwnerAuthorityRequired
        | Error::ServiceConnectionRequired
        | Error::StaleGithubApproval => {
            Refusal::ToolError("The owner must authorize the requested service and backing resources")
        }
        Error::CatalogChanged => Refusal::ToolError(
            "The service listing changed. Verify the listing before requesting access.",
        ),
        Error::Unavailable => Refusal::ToolError(
            "Access request could not be confirmed; retry with the same request_key",
        ),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ToolTarget {
    Document,
    Deliverable,
    Recovery,
    Proposal,
    Catalog,
    GuildQuestion,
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
    if name == "guild_ask" {
        return ToolTarget::GuildQuestion;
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
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tool_discovery_rule(docs, deliverable, recovery, catalog, result@)))]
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

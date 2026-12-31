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

// MCP Streamable HTTP protocol version, https://modelcontextprotocol.io/specification/2025-06-18/basic/transports
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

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

// Rule — Only the exact Guild question tool name enters its handler.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == guild_target_rule(name)))]
pub fn is_guild_question_tool(name: &str) -> bool {
    name == "guild_ask"
}

// Rule — The Guild question tool is advertised only if the question port is configured.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == guild_discovery_rule(configured)))]
pub fn advertise_guild_question(configured: bool) -> bool {
    configured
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
    if is_guild_question_tool(name) {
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GuildDiscovery {
    Absent,
    Append,
}

// Rule — Keep Guild after the ordered optional sections, and advertise it only with a Guild port.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures platform_sections_rule(docs, deliverable, recovery, catalog, questions, result)
))]
pub fn platform_tool_sections(
    docs: bool,
    deliverable: bool,
    recovery: bool,
    catalog: bool,
    questions: bool,
) -> ([Option<ToolSection>; 4], GuildDiscovery) {
    let sections = tool_discovery_sections(docs, deliverable, recovery, catalog);
    let guild = if advertise_guild_question(questions) {
        GuildDiscovery::Append
    } else {
        GuildDiscovery::Absent
    };
    (sections, guild)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ToolHeaders<'a> {
    pub origin: bool,
    pub protocol: Option<&'a str>,
    pub repeated_protocol: bool,
    pub authorization: &'a [u8],
    pub repeated_authorization: bool,
    pub media: Option<(&'a str, &'a str)>,
    pub repeated_media: bool,
}

// Rule — Check the observed header values in wire refusal order and return the original capability offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_tool_headers_rule(headers, result)))]
pub fn observed_tool_headers(headers: ToolHeaders<'_>) -> Result<usize, HeaderRefusal> {
    let protocol = !headers.repeated_protocol
        && match headers.protocol {
            Some(value) => value == MCP_PROTOCOL_VERSION,
            None => true,
        };
    let media = !headers.repeated_media
        && match headers.media {
            Some((kind, subtype)) => kind == "application" && subtype == "json",
            None => false,
        };
    let capability = capability_offset(headers.authorization, headers.repeated_authorization);
    accept_headers(headers.origin, protocol, capability, media)
}

// Rule — Only the exact recovery tool call uses the local ten-second dispatch budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == recovery_dispatch_rule(method, name)))]
pub fn recovery_dispatch_seconds(method: &str, name: Option<&str>) -> Option<u64> {
    if method == "tools/call" && matches!(name, Some(value) if value == RECOVERY_TOOL) {
        Some(10)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DecodedRpcId<'a> {
    Absent,
    Integer,
    Text(&'a str),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RpcEnvelope<'a> {
    pub bytes: usize,
    pub version: &'a str,
    pub method: &'a str,
    pub name: Option<&'a str>,
    pub params_object_or_null: bool,
    pub id: DecodedRpcId<'a>,
}

// Rule — Determine the body budget and JSON-RPC validity from the same decoded envelope.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == rpc_envelope_rule(envelope)))]
pub fn classify_rpc_envelope(envelope: RpcEnvelope<'_>) -> Frame {
    // Unicode General Category Cc covers U+0000–001F and U+007F–009F.
    let id_ok = match envelope.id {
        DecodedRpcId::Absent | DecodedRpcId::Integer => true,
        DecodedRpcId::Text(text) => text.as_bytes().len() <= 128
            && !text.chars().any(
                #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == control_scalar(scalar)))]
                |scalar: char| scalar <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&scalar),
            ),
        DecodedRpcId::Other => false,
    };
    classify_frame(
        envelope.bytes,
        is_document_tool_call(envelope.method, envelope.name),
        envelope.version == "2.0",
        envelope.method.as_bytes().len(),
        envelope.params_object_or_null,
        id_ok,
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CatalogSelector<'a> {
    Query { text: &'a str, limit: Option<usize> },
    Id(&'a str),
    Slug(&'a str),
}

// Keep the MCP selector schema aligned with layer2_core::sandbox::agent_access_catalog::CatalogLookup.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == catalog_query_rule(text, limit)))]
pub fn valid_catalog_query(text: &str, limit: Option<usize>) -> bool {
    if text.as_bytes().len() > 128 || !(1..=20).contains(&limit.unwrap_or(10)) {
        return false;
    }
    let mut edges = text.chars();
    let Some(first) = edges.next() else {
        return false;
    };
    let last = edges.next_back().unwrap_or(first);
    !first.is_whitespace()
        && !last.is_whitespace()
        && !text.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == catalog_unsafe_scalar(scalar)))]
            |scalar: char| matches!(scalar,
                '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{061c}' | '\u{200b}'..='\u{200f}'
                    | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            ),
        )
}

#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == catalog_key_rule(text, allow_id_punctuation)
))]
pub fn valid_catalog_key(text: &str, allow_id_punctuation: bool) -> bool {
    !text.as_bytes().is_empty()
        && text.as_bytes().len() <= 128
        && !text.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool =>
                ensures found == !catalog_key_scalar(scalar, allow_id_punctuation)
            ))]
            |scalar: char| {
                !(matches!(scalar, '0'..='9' | 'a'..='z' | 'A'..='Z' | '_' | '-')
                    || allow_id_punctuation && matches!(scalar, '.' | ':'))
            },
        )
}

// Rule — Validate the original selector and its optional bound before a catalog lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == catalog_selector_rule(selector)))]
pub fn valid_catalog_selector(selector: CatalogSelector<'_>) -> bool {
    match selector {
        CatalogSelector::Query { text, limit } => valid_catalog_query(text, limit),
        CatalogSelector::Id(text) => valid_catalog_key(text, true),
        CatalogSelector::Slug(text) => valid_catalog_key(text, false),
    }
}

// Rule — Give a retryable catalog result only for an unavailable catalog operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retry_catalog_rule(error)))]
pub fn retry_catalog(error: AccessErrorKind) -> bool {
    matches!(error, AccessErrorKind::Unavailable)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ToolIngress {
    pub parallel: usize,
    pub waiting: usize,
    pub queue_seconds: u64,
    pub body_seconds: u64,
    pub request_seconds: u64,
}

// Rule — Maintain independent waiter and processing bounds, with one overall request deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tool_ingress_rule(result)))]
pub const fn tool_ingress() -> ToolIngress {
    ToolIngress {
        parallel: 32,
        waiting: 128,
        queue_seconds: 2,
        body_seconds: 5,
        request_seconds: 15,
    }
}

// Rule — Carry the acquired permit only after a successful wait; both failure paths are busy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == entered_tool_slot_rule(acquired)))]
pub fn entered_tool_slot<T, E, F>(acquired: Result<Result<T, E>, F>) -> Option<T> {
    match acquired {
        Ok(Ok(permit)) => Some(permit),
        _ => None,
    }
}

// Rule — Keep a present decoded ID, including null, distinct from a missing field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == present_rpc_id_rule(decoded)))]
pub fn present_rpc_id<T, E>(decoded: Result<T, E>) -> Result<Option<T>, E> {
    match decoded {
        Ok(value) => Ok(Some(value)),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RpcDecodeFailure {
    SyntaxOrEof,
    DataOrIo,
}

// JSON-RPC reserved errors for parse failure and invalid request: https://www.jsonrpc.org/specification#error_object
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rpc_decode_error_rule(failure, result)))]
pub fn rpc_decode_error(failure: RpcDecodeFailure) -> i32 {
    match failure {
        RpcDecodeFailure::SyntaxOrEof => -32700,
        RpcDecodeFailure::DataOrIo => -32600,
    }
}

// Rule — An unconfigured tool cannot inspect arguments or execute a service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures installed_tool_rule(port, result)))]
pub fn installed_tool<T>(port: Option<T>) -> Result<T, MissingTool> {
    match port {
        Some(service) => Ok(service),
        None => Err(MissingTool),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct MissingTool;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DocumentCall {
    Publish,
    Update,
    Unknown,
}

// Rule — Only the exact document tool names select publication and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == document_call_rule(name)))]
pub fn document_call(name: &str) -> DocumentCall {
    if name == "publish_document" {
        DocumentCall::Publish
    } else if name == "update_document" {
        DocumentCall::Update
    } else {
        DocumentCall::Unknown
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RecoveryCall<T> {
    Unknown,
    InvalidArguments,
    Check(T),
}

// Rule — A missing service wins over invalid arguments. A configured check needs an empty object.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_call_rule(port, members, result)))]
pub fn recovery_call<T>(port: Option<T>, members: Option<usize>) -> RecoveryCall<T> {
    match port {
        None => RecoveryCall::Unknown,
        Some(service) if members == Some(0) => RecoveryCall::Check(service),
        Some(_) => RecoveryCall::InvalidArguments,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProposalStatus {
    Pending,
    Connecting,
    Applying,
    Succeeded,
    Denied,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ProposalReply<T> {
    pub is_error: bool,
    pub successor: Option<T>,
    pub guidance: &'static str,
}

// Rule — Only a failed attempt has a successor. Both denial and failure are tool errors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proposal_reply_rule(status, id, result)))]
pub fn proposal_reply<T>(status: ProposalStatus, id: T) -> ProposalReply<T> {
    let (is_error, successor, guidance) = match status {
        ProposalStatus::Pending => (false, None, "The request awaits owner approval. Reusing its key only observes this attempt; wait for CMA confirmation before using the service."),
        ProposalStatus::Connecting | ProposalStatus::Applying => (false, None, "The approved request is still being applied. Reuse this request key to observe it; do not create another attempt or use the service before CMA confirms success."),
        ProposalStatus::Succeeded => (false, None, "CMA confirmed this access update. Continue the original task in this conversation without creating another access request."),
        ProposalStatus::Denied => (true, None, "The owner denied this request. Its outcome is permanent for this key. Do not automatically resubmit or infer approval."),
        ProposalStatus::Failed => (true, Some(id), "This attempt failed; reusing its request_key returns the same failure and does not restart it. If the owner asks to try again, submit next_request as a new pending attempt. If your tool schema supports retry_of, also pass next_request_retry_of as retry_of; otherwise the three-field next_request works with the original cached schema, without restarting the conversation. The failed record remains unchanged and fresh owner approval is required. Do not retry the service until CMA confirms the new access update."),
    };
    ProposalReply {
        is_error,
        successor,
        guidance,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum QuestionOutcome {
    Posted,
    OutsideTurn,
    GrantEnded,
    Invalid,
    Conflict,
    Lost,
    Limit,
    Refused,
    Screen,
    Pending,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct QuestionReply {
    pub status: &'static str,
    pub guidance: &'static str,
    pub is_error: bool,
}

// Rule — Return only the fixed public status and instruction for the observed Guild outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures question_reply_rule(outcome, result)))]
pub fn question_reply(outcome: QuestionOutcome) -> QuestionReply {
    let (status, guidance, is_error) = match outcome {
        QuestionOutcome::Posted => (
            "posted",
            "Question posted. End this turn now. CMA will wait for the answer.",
            false,
        ),
        QuestionOutcome::OutsideTurn => (
            "guild_turn_required",
            "guild_ask requires the current Guild task turn.",
            true,
        ),
        QuestionOutcome::GrantEnded => (
            "guild_grant_ended",
            "Permission to ask has ended. Stop work.",
            true,
        ),
        QuestionOutcome::Invalid => (
            "guild_question_invalid",
            "Provide one nonempty question of at most 4096 UTF-8 bytes.",
            true,
        ),
        QuestionOutcome::Conflict => (
            "guild_question_conflict",
            "This turn already requested a different question. End the turn.",
            true,
        ),
        QuestionOutcome::Lost => (
            "guild_run_lost",
            "This run no longer holds the ticket. Stop work.",
            true,
        ),
        QuestionOutcome::Limit => (
            "guild_question_limit",
            "Guild refused the question at its limit. End the turn.",
            true,
        ),
        QuestionOutcome::Refused => (
            "guild_question_refused",
            "The question could not be posted. End the turn.",
            true,
        ),
        QuestionOutcome::Screen => (
            "guild_question_withheld",
            "The question could not be screened. End the turn.",
            true,
        ),
        QuestionOutcome::Pending => (
            "guild_question_pending",
            "Delivery is unconfirmed. End this turn and let CMA check it.",
            true,
        ),
        QuestionOutcome::Unavailable => (
            "guild_question_unavailable",
            "Delivery is unknown. Retry only the identical call.",
            true,
        ),
    };
    QuestionReply {
        status,
        guidance,
        is_error,
    }
}

// Rule — A missing Guild port reports OutsideTurn instead of forwarding a question.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == question_port_rule(port)))]
pub fn question_port<T>(port: Option<T>) -> Result<T, QuestionOutcome> {
    match port {
        None => Err(QuestionOutcome::OutsideTurn),
        Some(service) => Ok(service),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DocumentFailure {
    Unavailable,
    Conflict,
    NotFound,
    Other,
}

// Rule — Retry only the same unconfirmed save, preserve a newer revision and never cross owners.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result@ == document_failure_rule(error)))]
pub fn document_failure(error: DocumentFailure) -> &'static str {
    match error {
        DocumentFailure::Unavailable => "Save could not be confirmed. Retry the exact same request_key and content; do not claim the document was published.",
        DocumentFailure::Conflict => "The document changed. Preserve the owner's newer edits; do not overwrite with an old revision.",
        DocumentFailure::NotFound => "This Agent has no authority to update that document or is no longer active. Do not retry with another owner's document.",
        DocumentFailure::Other => "The document was not saved. Check its size, request key, title and Markdown.",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeliverableFailure {
    Inaccessible,
    DependencyUnavailable,
    VerificationFailed,
    Invalid,
    TooLarge,
    Changed,
    NotReady,
    RuntimeUnavailable,
    Busy,
    Unsupported,
    CapabilityUnavailable,
}

// Rule — Conceal inaccessible resources and distinguish transient dependencies from missing capability.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_failure_rule(error, result)))]
pub fn deliverable_failure(error: DeliverableFailure) -> (&'static str, bool, &'static str) {
    match error {
        DeliverableFailure::Inaccessible => ("not_accessible", false, "The resource is not accessible to this Agent. Check the exact resource and the current Agent authority; do not probe other resources."),
        DeliverableFailure::DependencyUnavailable => ("verification_unavailable", true, "A verification dependency is temporarily unavailable. Wait before retrying the same resource with current authority."),
        DeliverableFailure::VerificationFailed => ("verification_failed", false, "The resource could not be safely verified. Seek support with this reason code; do not include private paths, content or credentials."),
        DeliverableFailure::Invalid => ("invalid_resource", false, "Check the resource kind, exact file path (relative to your working directory or the Sandbox home) or published Agent artifact ID. The request or its verification data is invalid. Document references come from publish_document or update_document receipts."),
        DeliverableFailure::TooLarge => ("too_large", false, "The file exceeds the 32 MiB verification limit. Produce a smaller file and verify its exact path."),
        DeliverableFailure::Changed => ("resource_changed", false, "The file bytes or runtime identity changed during verification. Once stable, verify the intended file again and use only the newly returned marker."),
        DeliverableFailure::NotReady => ("runtime_not_ready", true, "Wait until this Agent's runtime is ready before retrying the same resource."),
        DeliverableFailure::RuntimeUnavailable => ("runtime_unavailable", true, "The runtime file operation is temporarily unavailable. Wait before retrying the same resource."),
        DeliverableFailure::Busy => ("runtime_busy", true, "The runtime has no available request capacity. Wait before retrying the same resource."),
        DeliverableFailure::Unsupported => ("runtime_unsupported", false, "This runtime does not support the required file operation. Repeating the request cannot add that capability."),
        DeliverableFailure::CapabilityUnavailable => ("verification_unavailable", false, "The required verification capability is unavailable. Check service availability and configuration before trying again."),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RecoveryActionKind {
    OpenScreen,
    EnableBrowser,
    TakeControl,
    Recheck,
    ManualReview,
}

// Rule — Omit the internal recheck from the owner-facing text but retain every other action.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == recovery_action_rule(action)))]
pub fn show_recovery_action(action: RecoveryActionKind) -> bool {
    !matches!(action, RecoveryActionKind::Recheck)
}

// Rule — Include document guidance exactly when the document service is installed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result@ == document_instructions_rule(installed, text)))]
pub fn document_instructions(installed: bool, text: &str) -> &str {
    if installed {
        text
    } else {
        ""
    }
}

// Rule — Admit the identity at most once and keep the old window start when it already exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rate_entry_rule(active, previous, now, result)))]
pub fn rate_entry<T>(active: usize, previous: Option<(T, u16)>, now: T) -> Option<(T, u16)> {
    let (start, used) = match previous {
        Some((start, count)) => (start, Some(count)),
        None => (now, None),
    };
    match rate_admission(active, used) {
        Some(count) => Some((start, count)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum UnavailableReason {
    AcceptTimeout,
    AuthenticationUnavailable,
}

/// Select the diagnostic label from the response's availability reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures availability_reason_rule(reason, result)
))]
pub fn availability_reason(reason: Option<UnavailableReason>) -> Option<&'static str> {
    match reason {
        None => None,
        Some(UnavailableReason::AcceptTimeout) => Some("accept_timeout"),
        Some(UnavailableReason::AuthenticationUnavailable) => Some("authentication_unavailable"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentCard<'a> {
    pub name: &'static str,
    pub version: &'a str,
    pub url: &'a str,
    pub cache_control: &'static str,
    pub streaming: bool,
    pub activity_items: bool,
    pub client_tools: bool,
    pub cancel: bool,
    pub rich_input: bool,
    pub binding: &'static str,
    pub conversation: &'static str,
    pub responses: &'static str,
    pub scheme: &'static str,
}

/// Declare the capabilities and routes that the provider discovery endpoint advertises.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures agent_card_rule(base, version, result)
))]
pub fn agent_card_plan<'a>(base: &'a str, version: &'a str) -> AgentCard<'a> {
    AgentCard {
        name: "CMA Codex provider",
        version,
        url: base,
        cache_control: "no-store",
        streaming: true,
        activity_items: true,
        client_tools: false,
        cancel: true,
        rich_input: false,
        binding: "/api/v1/cmaeg/bindings/{binding_id}",
        conversation: "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}",
        responses: "/api/v2/responses",
        scheme: "bearer-agent-key",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UnavailableInterface {
    A2a,
    Mcp,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InterfaceRefusal {
    pub status: u16,
    pub problem: &'static str,
    pub code: &'static str,
    pub cache_control: &'static str,
    pub interface: &'static str,
    pub detail: &'static str,
}

/// Keep a common refusal shape and name the protocol addressed by the route.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures interface_refusal_rule(interface, result)
))]
pub fn interface_refusal(interface: UnavailableInterface) -> InterfaceRefusal {
    let (interface, detail) = match interface {
        UnavailableInterface::A2a => ("a2a", "The a2a interface is not yet available."),
        UnavailableInterface::Mcp => ("mcp", "The mcp interface is not yet available."),
    };
    InterfaceRefusal {
        // RFC 9110 §15.6.2 defines 501 Not Implemented.
        status: 501,
        problem: "interface-not-available",
        code: "interface_not_available",
        cache_control: "no-store",
        interface,
        detail,
    }
}

/// Keep the longest leading part whose final byte is not a slash.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures public_base_end_rule(bytes@, result as int)
))]
pub fn public_base_end(bytes: &[u8]) -> usize {
    let mut end = bytes.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            end <= bytes.len(),
            forall|i: int| end as int <= i < bytes@.len() ==> #[trigger] bytes@[i] == b'/',
        decreases end
    ))]
    while end > 0 && bytes[end - 1] == b'/' {
        end -= 1;
    }
    end
}

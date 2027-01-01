//! Bounded correlation storage; returned replies keep their channel allocation.

use super::super::PendingCall;
use crate::hosted::live::retained_json::JsonFrame;
use crate::ingress_budget::diagnostic::text;
use crate::ingress_budget::{
    AllocationPlan, IngressClass, IngressOwnershipPolicy, IngressWorkScope, ReservationBundle,
};
use crate::{
    hosted_acp_identity as identity_owner,
    hosted_acp_identity_policy::{descriptor_layout_expansion, handshake_descriptor_add, rpc_correlation_bytes},
};

// formal: blocked — Keep the actual optional correlation reserve through Bridge ownership. | Typed ingress reservation | Admit exactly the original formatting and namespace storage only when a policy is present. | hosted::live::acp::ingress::tests::bridge_identity_custody_survives_shared_owners_and_refuses_before_copying
pub(in crate::hosted::live) fn bridge_identity_storage(
    policy: Option<&IngressOwnershipPolicy>,
) -> crate::Result<Option<ReservationBundle>> {
    policy
        .map(|policy| {
            policy.reserve(
                IngressClass::Data,
                AllocationPlan::new(
                    "bridge correlation identities",
                    // Hex formatting can grow while the previous buffer remains live.
                    // The RPC namespace is a canonical UUID, independent of the digest.
                    &[3 * 64, 2 * 36],
                )?,
            )
        })
        .transpose()
}

// formal: blocked — Prepare the complete original descriptor layout. | Pinned ACP schema layout and allocation plan | Use the observed endpoint and optional credential lengths, the checked string expansion and the original typed and JSON overlap. | hosted::live::acp::ingress::allocation_tests::isolated_typed_allocation_contract
pub(in crate::hosted::live) fn http_descriptor_plan(
    endpoint_bytes: usize,
    credential_bytes: Option<usize>,
) -> crate::Result<AllocationPlan> {
    use agent_client_protocol_schema::v1::HttpHeader;
    use serde_json::Value;
    let measured = AllocationPlan::new(
        "HTTP descriptor strings",
        &[
            endpoint_bytes,
            credential_bytes.unwrap_or(0),
            concat!(
                "type",
                "name",
                "url",
                "headers",
                "name",
                "value",
                "http",
                "cma_channel",
                "Authorization",
                "Bearer "
            )
            .len(),
        ],
    )?
    .requested_bytes();
    let strings = descriptor_layout_expansion(measured)
        .ok_or_else(|| crate::AdapterError::Rejected(text("HTTP descriptor layout overflow")))?;
    // Schema 1.11 builds an HTTP descriptor with four fields and at most one
    // two-field header. Cover typed strings (including format growth), the
    // serialized tree and its session-parameter copy. Each map entry may own a
    // whole BTree node. Array capacities include the minimum four-slot growth.
    let node = 11 * size_of::<(String, Value)>() + 14 * size_of::<usize>();
    AllocationPlan::new(
        "HTTP tool descriptor preparation",
        &[
            strings,
            2 * 6 * node,
            4 * size_of::<HttpHeader>(),
            8 * size_of::<Value>(),
        ],
    )
}

// formal: blocked — Compute the original handshake preparation charge before issuing requests. | Typed ACP settings and allocation plan | Accumulate the actual tool descriptors in original order and charge the settings and correlation overlap. | hosted::live::acp::ingress::allocation_tests::isolated_typed_allocation_contract
pub(in crate::hosted::live) fn handshake_plan(
    cwd: &str,
    settings: &crate::hosted::live::HostedAgentOpenSettings,
    correlation_bytes: usize,
) -> crate::Result<AllocationPlan> {
    let descriptors = [
        settings
            .channel_tool
            .as_ref()
            .map(|value| value.acp_server_plan()),
        settings
            .provider_tool
            .as_ref()
            .map(|value| value.acp_server_plan()),
        settings
            .access_tool
            .as_ref()
            .map(|value| value.acp_server_plan()),
    ];
    let mut tools = 0usize;
    for descriptor in descriptors.into_iter().flatten() {
        tools = handshake_descriptor_add(tools, descriptor?.requested_bytes())
            .ok_or_else(|| {
                crate::AdapterError::Rejected(text("handshake descriptor layout overflow"))
            })?;
    }
    let node = 11 * size_of::<(String, serde_json::Value)>() + 14 * size_of::<usize>();
    // Initialization has twelve map entries; load/new/mode needs at most three.
    // Their source JSON precedes begin()'s independently admitted request copy.
    // Include both tool-list vectors, initialize's capability vector, two local
    // session copies, and timing's parent/subphase/temporary-rebind identities.
    AllocationPlan::new(
        "handshake request preparation",
        &[
            tools,
            15 * node,
            12 * size_of::<serde_json::Value>(),
            concat!(
                "protocolVersionclientCapabilitiesfsreadTextFilewriteTextFile",
                "elicitationurl_metajetbrainsairversioncapabilitiessessionFailure",
                "sessionIdcwdmcpServersmodeId"
            )
            .len(),
            cwd.len(),
            settings.permission_mode.as_ref().map_or(0, String::len),
            settings
                .retained_settings
                .as_ref()
                .and_then(|settings| settings.model.as_ref())
                .map_or(0, String::capacity),
            settings
                .retained_settings
                .as_ref()
                .and_then(|settings| settings.restart_instructions.as_ref())
                .map_or(0, String::capacity),
            2 * 1024,
            3 * 36,
            correlation_bytes,
            correlation_bytes,
        ],
    )
}

// formal: no decision — Forward the original protocol version to its capability constructor.
pub(in crate::hosted::live) fn initialization_params() -> serde_json::Value {
    identity_owner::initialization_params(super::super::PROTOCOL_VERSION)
}

// formal: blocked — Admit the original outgoing tree preparation only for an admitted caller. | Serde shape traversal and ingress reservation | Reserve the observed retained layout plus original envelope storage before encoding. | hosted::live::acp::ingress::allocation_tests::isolated_typed_allocation_contract
pub(in crate::hosted::live) fn json_storage(
    policy: Option<&IngressOwnershipPolicy>,
    value: &impl serde::Serialize,
) -> crate::Result<Option<ReservationBundle>> {
    policy
        .map(|policy| {
            policy.reserve(
                IngressClass::Data,
                AllocationPlan::new(
                    "outgoing JSON preparation",
                    &[
                        super::typed::Shape::serialized(value)?.retained::<serde_json::Value>()?,
                        // The sessionId/prompt wrapper and their copied keys/identity.
                        2 * (11 * size_of::<(String, serde_json::Value)>()
                            + 14 * size_of::<usize>()),
                        1024 + 32,
                    ],
                )?,
            )
        })
        .transpose()
}

// formal: blocked — Reserve the actual request and correlation envelope before copying. | Borrowed JSON shape and ingress reservation | Charge the original scope from the observed parameter tree, method and checked namespace sizing. | hosted::live::acp::ingress::allocation_tests::isolated_typed_allocation_contract
pub(in crate::hosted::live) fn request_scope(
    policy: &IngressOwnershipPolicy,
    params: &serde_json::Value,
    method: &str,
    namespace: &str,
) -> crate::Result<IngressWorkScope> {
    let shape = super::typed::Shape::inspect(params)?;
    // The generated id is a namespace, an i64 decimal and separators; durable
    // prompt ids are 77 bytes. json! copies both params and these envelope fields.
    let id = rpc_correlation_bytes(namespace.len())
        .ok_or_else(|| crate::AdapterError::Rejected(text("RPC correlation layout overflow")))?;
    let node = 11 * size_of::<(String, serde_json::Value)>() + 14 * size_of::<usize>();
    policy
        .reserve(
            IngressClass::Data,
            AllocationPlan::new(
                "RPC request preparation",
                &[
                    shape.retained::<serde_json::Value>()?,
                    4 * node,
                    3 * id,
                    method.len(),
                    64,
                ],
            )?,
        )
        .map(IngressWorkScope::new)
}

pub(in crate::hosted::live) struct PendingAdmission;
pub(in crate::hosted::live) type PendingCalls = identity_owner::PendingCalls<PendingAdmission>;
pub(in crate::hosted::live) type PendingReply = identity_owner::PendingReply<PendingAdmission>;

impl identity_owner::PendingStorage for PendingAdmission {
    type Policy = IngressOwnershipPolicy;
    type Table = ReservationBundle;
    type Scope = IngressWorkScope;
    type Frame = JsonFrame;
    type Entry = PendingCall;
    type Error = crate::AdapterError;

    // formal: blocked — Admit the fixed original pending table before allocation. | HashMap layout and ingress reservation | Charge the original bucket and control layout with the supplied policy. | hosted::live::acp::ingress::startup_tests::bounded_pending_calls_refuse_without_evicting_original_waiters
    fn reserve_table(policy: &Self::Policy) -> crate::Result<Self::Table> {
        // Preserve the original hashbrown 7/8 table load and control-byte layout.
        let buckets = (identity_owner::MAX_PENDING_CALLS * 8).div_ceil(7).next_power_of_two();
        policy.reserve(
            IngressClass::Data,
            AllocationPlan::new("pending RPC table", &[
                buckets * (size_of::<(String, PendingCall)>() + 1),
                16 + align_of::<(String, PendingCall)>(),
            ])?,
        )
    }

    // formal: blocked — Admit the original correlation scope before oneshot construction. | Tokio oneshot layout and ingress reservation | Charge the actual correlation bytes and original channel owner. | hosted::live::acp::ingress::startup_tests::rpc_channel_custody_survives_removal_and_returned_json_survives_caller
    fn reserve_call(policy: &Self::Policy, id: &str) -> crate::Result<Self::Scope> {
        policy.reserve(
            IngressClass::Data,
            AllocationPlan::new("pending RPC correlation", &[
                id.len(),
                size_of::<Option<JsonFrame>>() + 12 * size_of::<usize>(),
                crate::ingress_budget::sizing::shared_owner_bytes::<()>(),
            ])?,
        ).map(IngressWorkScope::new)
    }

    // formal: no decision — Construct the fixed original pending-call diagnostic.
    fn at_capacity() -> Self::Error {
        crate::AdapterError::AtCapacity(text("pending runtime calls reached their bound"))
    }

    // formal: no decision — Retain the same sender, prompt flag and original storage.
    fn entry(answer: tokio::sync::oneshot::Sender<JsonFrame>, prompt: bool, storage: Option<IngressWorkScope>) -> PendingCall {
        PendingCall { answer, prompt, _storage: storage }
    }
}

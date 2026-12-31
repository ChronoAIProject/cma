//! Identity and BSON marker decisions for the original cold Create allocation.

use cma_kit_mongo::integer::signed_value;
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ColdAllocationTarget<'a> {
    pub allocation_id: &'a str,
    pub has_claim: bool,
    pub has_controller: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ColdDispatchContext<'a> {
    pub sandbox_id: &'a str,
    pub operation_id: &'a str,
    pub originating_fence: u64,
    pub write_fence: u64,
    pub runtime_generation: u64,
    pub kind: MajorOpKind,
    pub uses_sandbox_resource: bool,
    pub target: Option<ColdAllocationTarget<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ColdDispatch<'a> {
    pub sandbox_id: &'a str,
    pub allocation_id: &'a str,
    pub operation_id: &'a str,
    pub originating_fence: u64,
    pub runtime_generation: u64,
    pub bson_origin_fence: i64,
    pub bson_runtime_generation: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdDispatchRefusal {
    Invalid,
    OriginFence,
    RuntimeGeneration,
}

/// Qualify the original unclaimed cold allocation before checking its two BSON widths.
#[cfg_attr(verus_keep_ghost, verus_spec(qualified => ensures cold_dispatch_identity_rule(&context, qualified)))]
pub fn cold_dispatch_identity(
    context: ColdDispatchContext<'_>,
) -> Result<ColdDispatch<'_>, ColdDispatchRefusal> {
    let target = context.target.ok_or(ColdDispatchRefusal::Invalid)?;
    if target.has_claim
        || target.has_controller
        || !matches!(context.kind, MajorOpKind::ProvisionSandbox)
        || !context.uses_sandbox_resource
        || context.operation_id.is_empty()
        || context.originating_fence == 0
        || context.originating_fence > context.write_fence
        || context.runtime_generation == 0
        || !cold_allocation_name_matches(
            context.sandbox_id.as_bytes(),
            target.allocation_id.as_bytes(),
        )
    {
        return Err(ColdDispatchRefusal::Invalid);
    }
    let bson_origin_fence =
        signed_value(context.originating_fence).ok_or(ColdDispatchRefusal::OriginFence)?;
    let bson_runtime_generation =
        signed_value(context.runtime_generation).ok_or(ColdDispatchRefusal::RuntimeGeneration)?;
    Ok(ColdDispatch {
        sandbox_id: context.sandbox_id,
        allocation_id: target.allocation_id,
        operation_id: context.operation_id,
        originating_fence: context.originating_fence,
        runtime_generation: context.runtime_generation,
        bson_origin_fence,
        bson_runtime_generation,
    })
}

/// Rule — A cold allocation name consists of the fixed allocation prefix and the full Sandbox ID.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures cold_allocation_name_result(sandbox@, allocation@, matches)))]
pub fn cold_allocation_name_matches(sandbox: &[u8], allocation: &[u8]) -> bool {
    let allocation_len = allocation.len();
    if allocation_len.checked_sub(4) != Some(sandbox.len())
        || allocation[0] != b's'
        || allocation[1] != b'b'
        || allocation[2] != b'x'
        || allocation[3] != b'-'
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= sandbox@.len(),
            allocation_len == allocation@.len(),
            allocation_len as int == sandbox@.len() + 4,
            allocation@[0] == 115 && allocation@[1] == 98
                && allocation@[2] == 120 && allocation@[3] == 45,
            forall|i: int| 0 <= i < index ==> #[trigger] sandbox@[i] == allocation@[i + 4],
        decreases sandbox@.len() - index,
    ))]
    while index < sandbox.len() {
        if sandbox[index] != allocation[index + 4] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderPostVersion {
    pub field: &'static str,
    pub value: i32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationMarker<'a> {
    pub dispatch: ColdDispatch<'a>,
    pub version: Option<ProviderPostVersion>,
}

/// Add the original provider POST schema tag to the qualified dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(marker => ensures journaled_marker_rule(dispatch, &marker)))]
pub fn journaled_marker(dispatch: ColdDispatch<'_>) -> AllocationMarker<'_> {
    AllocationMarker {
        dispatch,
        version: Some(ProviderPostVersion {
            field: "provider_post_version",
            value: 1,
        }),
    }
}

/// Preserve the historical plain marker followed by its journaled form.
#[cfg_attr(verus_keep_ghost, verus_spec(markers => ensures allocation_marker_forms_rule(dispatch, &markers)))]
pub fn allocation_marker_forms(dispatch: ColdDispatch<'_>) -> [AllocationMarker<'_>; 2] {
    [
        AllocationMarker {
            dispatch,
            version: None,
        },
        journaled_marker(dispatch),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderLiveAuthority<'a> {
    pub phase: OpExecPhase,
    pub status: &'static str,
    pub require_live_lease: bool,
    pub marker_path: &'static str,
    pub marker: AllocationMarker<'a>,
}

/// Require the current numbered phase and the live lease for the original dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(authority => ensures provider_live_authority_rule(phase, dispatch, &authority)))]
pub fn provider_live_authority(
    phase: OpExecPhase,
    dispatch: ColdDispatch<'_>,
) -> ProviderLiveAuthority<'_> {
    ProviderLiveAuthority {
        phase,
        status: "provisioning",
        require_live_lease: true,
        marker_path: "$op_create_allocation_dispatch",
        marker: journaled_marker(dispatch),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderReceiptAuthority<'a> {
    pub sandbox_path: &'static str,
    pub sandbox_id: &'a str,
    pub terms: [ReceiptEquality<'a>; 3],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiptEquality<'a> {
    Status {
        path: &'static str,
        value: &'static str,
    },
    Marker {
        path: &'static str,
        marker: AllocationMarker<'a>,
    },
    Operation {
        path: &'static str,
        id: &'a str,
    },
}

/// Attach a returning POST to its original Sandbox and dispatch, even after takeover.
#[cfg_attr(verus_keep_ghost, verus_spec(authority => ensures provider_receipt_authority_rule(dispatch, &authority)))]
pub fn provider_receipt_authority(dispatch: ColdDispatch<'_>) -> ProviderReceiptAuthority<'_> {
    ProviderReceiptAuthority {
        sandbox_path: "_id",
        sandbox_id: dispatch.sandbox_id,
        terms: [
            ReceiptEquality::Status {
                path: "$status",
                value: "provisioning",
            },
            ReceiptEquality::Marker {
                path: "$op_create_allocation_dispatch",
                marker: journaled_marker(dispatch),
            },
            ReceiptEquality::Operation {
                path: "$op_lease.op_id",
                id: dispatch.operation_id,
            },
        ],
    }
}

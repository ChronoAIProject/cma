//! Durable home allocation requests; physical storage belongs to the adapter.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{AdapterError, Result};
#[cfg(verus_keep_ghost)]
include!("home_volume_prepared_equality_spec.rs");

use crate::agent_sandbox::retained_native_claim_matches;
#[cfg(verus_keep_ghost)]
use crate::agent_sandbox::retained_native_claim_equal;
pub use cma_runtime_wire::home_request_equality::same_volume_request;
#[cfg(verus_keep_ghost)]
pub use cma_runtime_wire::home_request_equality::volume_request_equal;

use cma_sandbox_contract::home_receipt::{
    home_receipt_decision, HomeAllocation, HomeReceiptIdentity, HomeReceiptRefusal,
    NativeHomeIdentity,
};

pub use cma_runtime_wire::home_volume::{
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest, HomeVolumeScope,
};

/// Opaque physical identity. Reusing a reference cannot replace its generation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeVolumeReceipt {
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub native_authority: Option<Box<crate::agent_sandbox::NativePoolHomeOrigin>>,
    pub volume_id: String,
    pub request_sha256: String,
    pub storage_reference: String,
    pub storage_generation: String,
}

/// Compare both original claims when both receipts retain native authority.
// Rule — Compare the volume, digest, storage generation and locator, and the entire optional native authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_volume_receipt_result(l, r, result)))]
pub fn same_prepared_volume_receipt(l: &HomeVolumeReceipt, r: &HomeVolumeReceipt) -> bool {
    l.volume_id.as_str() == r.volume_id.as_str()
        && l.request_sha256.as_str() == r.request_sha256.as_str()
        && l.storage_reference.as_str() == r.storage_reference.as_str()
        && l.storage_generation.as_str() == r.storage_generation.as_str()
        && match (&l.native_authority, &r.native_authority) {
            (Some(a), Some(b)) => {
                a.sandbox_uid.as_str() == b.sandbox_uid.as_str()
                    && a.pvc_uid.as_str() == b.pvc_uid.as_str()
                    && retained_native_claim_matches(&a.claim, &b.claim)
            }
            (None, None) => true,
            _ => false,
        }
}

impl HomeVolumeReceipt {
    // formal: blocked — Validate the request, then compare its volume, digest and layout with this receipt and its claim. | cross-crate call | Sandbox Contract proves home_receipt_decision. This function computes the request digest and renders the refusal text of each check. | provider::home_volumes_tests::claim_validation_rejects_lineage_storage_and_ownership_changes
    pub fn validate_for(&self, request: &HomeVolumeRequest) -> Result<()> {
        request.validate()?;
        home_receipt_decision(
            HomeReceiptIdentity {
                volume_id: &self.volume_id,
                request_sha256: &self.request_sha256,
                storage_reference: &self.storage_reference,
                storage_generation: &self.storage_generation,
            },
            HomeAllocation {
                request,
                volume_id: &request.volume_id,
                request_sha256: &request.computed_sha256(),
                native: request.policy.is_native_vct(),
            },
            self.native_authority
                .as_deref()
                .map(|origin| NativeHomeIdentity {
                    home: &origin.claim.request.home,
                    pvc_uid: &origin.pvc_uid,
                    sandbox_name: origin.claim.sandbox_name.as_deref(),
                }),
            |claimed: &HomeVolumeRequest, requested| claimed == requested,
        )
        .map_err(|refusal| {
            invalid(match refusal {
                HomeReceiptRefusal::Allocation => {
                    "home storage receipt does not match its allocation"
                }
                HomeReceiptRefusal::MissingAuthority => "native home authority is missing",
                HomeReceiptRefusal::Authority => {
                    "native home authority does not match its allocation"
                }
                HomeReceiptRefusal::Unassigned => "native home has no assigned Sandbox",
                HomeReceiptRefusal::LegacyAuthority => {
                    "legacy home cannot change controller ownership mode"
                }
            })
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeVolumeAttachment {
    pub request: HomeVolumeRequest,
    pub receipt: HomeVolumeReceipt,
}

impl HomeVolumeAttachment {
    pub fn identity(&self) -> Result<String> {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
        self.receipt.validate_for(&self.request)?;
        let encoded = serde_json::to_vec(self)
            .map_err(|_| invalid("durable home identity cannot be encoded"))?;
        Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(encoded)))
    }

    pub fn validate_for(&self, sandbox_id: &str) -> Result<()> {
        self.receipt.validate_for(&self.request)?;
        if self.request.sandbox_id != sandbox_id {
            return Err(invalid("home storage belongs to another sandbox"));
        }
        Ok(())
    }
}

/// Exact native home and allocation observed absent by its provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeHomeFinality {
    home: HomeVolumeAttachment,
}

impl NativeHomeFinality {
    pub fn home(&self) -> &HomeVolumeAttachment {
        &self.home
    }
}

/// The scoped reads have finished. Only the first dispatcher may poll the POST.
pub enum HomePreparation<'a> {
    Existing(HomeVolumeReceipt),
    Create(
        futures_util::future::BoxFuture<
            'a,
            Result<(HomeVolumeReceipt, Option<crate::HomeProvisionReceipt>)>,
        >,
    ),
}

impl HomePreparation<'_> {
    pub async fn finish(self) -> Result<(HomeVolumeReceipt, Option<crate::HomeProvisionReceipt>)> {
        match self {
            Self::Existing(receipt) => Ok((receipt, None)),
            Self::Create(post) => post.await,
        }
    }

    pub fn observed(self) -> Result<HomeVolumeReceipt> {
        match self {
            Self::Existing(receipt) => Ok(receipt),
            Self::Create(_) => Err(AdapterError::Unavailable(
                "original Home POST is unresolved".into(),
            )),
        }
    }
}

/// Control-plane storage effects. Runtime teardown alone never releases a home.
#[async_trait::async_trait]
pub trait HomeVolumeStore: Send + Sync {
    /// Prove the original allocation is absent, without changing provider state.
    async fn confirm_allocation_absent(&self, _home: &HomeVolumeAttachment) -> Result<()> {
        Err(AdapterError::Unsupported(
            "exact allocation absence is unavailable".into(),
        ))
    }

    /// Read-only settlement for a native controller-owned home.
    /// The recorded scope, Claim, Sandbox and storage UIDs travel with the proof.
    async fn observe_native_home_finality(
        &self,
        home: &HomeVolumeAttachment,
    ) -> Result<NativeHomeFinality> {
        home.validate_for(&home.request.sandbox_id)?;
        if !home.request.policy.is_native_vct()
            || !home
                .request
                .scope
                .as_ref()
                .is_some_and(|scope| self.accepts_scope(scope))
        {
            return Err(invalid(
                "native home finality has no matching provider scope",
            ));
        }
        self.confirm_allocation_absent(home).await?;
        Ok(NativeHomeFinality { home: home.clone() })
    }

    async fn delete_original_home(
        &self,
        _original: &crate::HomeProvisionReceipt,
        _operation_id: &str,
    ) -> Result<crate::HomeDeleteReceipt> {
        Err(AdapterError::Unsupported(
            "exact original home deletion is unavailable".into(),
        ))
    }
    async fn observe_home_finality(
        &self,
        _delete: &crate::HomeDeleteReceipt,
    ) -> Result<crate::HomeFinalityReceipt> {
        Err(AdapterError::Unsupported(
            "original home claim absence is unavailable".into(),
        ))
    }
    async fn prepare_receipted(
        &self,
        _request: &HomeVolumeRequest,
        _operation_id: &str,
    ) -> Result<crate::HomeProvisionReceipt> {
        Err(AdapterError::Unsupported(
            "original home creation acknowledgement is unavailable".into(),
        ))
    }
    /// Optional evidence capability. Absence never grants deletion provenance.
    fn allocation_scope(&self) -> Option<HomeVolumeScope> {
        None
    }
    /// Historical authorities accepted by an explicit migration router.
    fn accepts_scope(&self, scope: &HomeVolumeScope) -> bool {
        self.allocation_scope().as_ref() == Some(scope)
    }
    /// Complete, validated inventory in this controller's storage scope.
    async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>>;

    /// Optional incremental discovery for bounded background maintenance.
    /// Production stores checkpoint every external read; small in-memory
    /// implementations may retain the existing single-operation inventory.
    fn inventory_cursor(&self) -> Option<Box<dyn crate::InventoryCursor<HomeVolumeAttachment>>> {
        None
    }
    /// Complete read-only preparation before the worker claims a single send.
    async fn plan_dispatch<'a>(
        &'a self,
        request: &'a HomeVolumeRequest,
        _operation: &'a str,
    ) -> Result<HomePreparation<'a>> {
        Ok(HomePreparation::Create(Box::pin(async move {
            Ok((self.prepare(request).await?, None))
        })))
    }
    async fn prepare(&self, request: &HomeVolumeRequest) -> Result<HomeVolumeReceipt>;
    async fn verify(&self, attachment: &HomeVolumeAttachment) -> Result<()>;
    /// Release snapshot/export resources after all capture workers have stopped.
    /// Providers without disk snapshot support have no dependent resources.
    async fn remove_captures(&self, attachment: &HomeVolumeAttachment) -> Result<()> {
        attachment.receipt.validate_for(&attachment.request)
    }
    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> Result<()>;
}

pub(crate) use cma_runtime_wire::home_volume::identifier;

fn invalid(detail: &str) -> AdapterError {
    AdapterError::Rejected(detail.into())
}

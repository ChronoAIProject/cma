//! Durable home allocation requests; physical storage belongs to the adapter.

use sha2::{Digest, Sha256};

use crate::agent_sandbox::{NativePoolClaimRequest, NativePoolHomeOrigin};
use crate::{AdapterError, Result};
use cma_sandbox_contract::home_receipt::{
    home_receipt_decision, HomeAllocation, HomeReceiptIdentity, HomeReceiptRefusal,
    NativeHomeIdentity,
};
use cma_runtime_wire::home_volume::HomeVolumeAuthority;

pub use cma_runtime_wire::home_volume::{
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest, HomeVolumeScope,
};

/// Exact persisted receipt with the provider's original typed authority.
pub type HomeVolumeReceipt = cma_runtime_wire::home_volume::HomeVolumeReceipt<NativePoolClaimRequest>;

/// Persisted allocation and its exact Adapter receipt.
pub type HomeVolumeAttachment =
    cma_runtime_wire::home_volume::HomeVolumeAttachment<NativePoolClaimRequest>;

impl HomeVolumeAuthority for NativePoolClaimRequest {
    type Error = AdapterError;

    // formal: no decision — Borrow the allocation request stored with this Claim.
    fn home_request(&self) -> &HomeVolumeRequest {
        &self.home
    }

    // formal: core — The provider checks the request first and renders the checked receipt refusal. | cma_sandbox_contract::home_receipt::home_receipt_decision
    fn validate_receipt(receipt: &HomeVolumeReceipt, request: &HomeVolumeRequest) -> Result<()> {
        request.validate()?;
        home_receipt_decision(
            HomeReceiptIdentity {
                volume_id: &receipt.volume_id,
                request_sha256: &receipt.request_sha256,
                storage_reference: &receipt.storage_reference,
                storage_generation: &receipt.storage_generation,
            },
            HomeAllocation {
                request,
                volume_id: &request.volume_id,
                request_sha256: &request.computed_sha256(),
                native: request.policy.is_native_vct(),
            },
            receipt.native_authority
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

    fn attachment_identity(attachment: &HomeVolumeAttachment) -> Result<String> {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
        attachment.receipt.validate_for(&attachment.request)?;
        let encoded = serde_json::to_vec(attachment)
            .map_err(|_| invalid("durable home identity cannot be encoded"))?;
        Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(encoded)))
    }

    fn validate_attachment(attachment: &HomeVolumeAttachment, sandbox_id: &str) -> Result<()> {
        attachment.receipt.validate_for(&attachment.request)?;
        if attachment.request.sandbox_id != sandbox_id {
            return Err(invalid("home storage belongs to another sandbox"));
        }
        Ok(())
    }

    fn validate_origin(
        origin: &NativePoolHomeOrigin,
        namespace: &str,
        controller: &str,
        request: &HomeVolumeRequest,
    ) -> Result<()> {
        crate::agent_sandbox::validate_native_home_origin(origin, namespace, controller, request)
    }

    fn storage_reference(origin: &NativePoolHomeOrigin) -> Result<String> {
        crate::agent_sandbox::native_home_storage_reference(origin)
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

//! Durable home allocation requests; physical storage belongs to the adapter.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{AdapterError, Result};

mod prepared_equality;
pub use prepared_equality::{
    same_prepared_volume_receipt, PreparedVolumeAuthority,
    PreparedVolumeReceipt,
};
#[cfg(verus_keep_ghost)]
pub use prepared_equality::prepared_volume_receipt_equal;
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeVolumeReceipt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_authority: Option<Box<crate::agent_sandbox::NativePoolHomeOrigin>>,
    pub volume_id: String,
    pub request_sha256: String,
    pub storage_reference: String,
    pub storage_generation: String,
}

/// Borrow every receipt field and observe its exact recorded Claim once.
// formal: blocked — Read the original receipt and its optional provider authority. | k8s-openapi and BTreeMap traversal | Borrow every receipt and origin field and use the provider-owned Claim observation. | prepared_volume_receipt_boundary::retained_receipt_refuses_each_identity_change
pub fn observe_prepared_volume_receipt(
    receipt: &HomeVolumeReceipt,
) -> PreparedVolumeReceipt<'_> {
    use crate::agent_sandbox::{retained_native_claim_fields, NativePoolHomeOrigin};

    let HomeVolumeReceipt {
        volume_id,
        request_sha256,
        storage_reference,
        storage_generation,
        native_authority,
    } = receipt;
    PreparedVolumeReceipt {
        volume_id,
        request_sha256,
        storage_reference,
        storage_generation,
        native_authority: native_authority.as_deref().map(
            |NativePoolHomeOrigin { sandbox_uid, pvc_uid, claim }| PreparedVolumeAuthority {
                sandbox_uid,
                pvc_uid,
                claim: retained_native_claim_fields(claim),
            },
        ),
    }
}

impl HomeVolumeReceipt {
    // formal: no decision — Validate the original Wire request and carry its allocation into cma_sandbox_contract::home_receipt::home_receipt_decision with cma_runtime_wire::home_request_equality::same_volume_request.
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
            cma_runtime_wire::home_request_equality::same_volume_request,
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
    // formal: no decision — Validate the original receipt and encode the original attachment with serde_json::to_vec before hashing and base64 encoding its bytes.
    pub fn identity(&self) -> Result<String> {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
        self.receipt.validate_for(&self.request)?;
        let encoded = serde_json::to_vec(self)
            .map_err(|_| invalid("durable home identity cannot be encoded"))?;
        Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(encoded)))
    }

    // formal: blocked — Preserve receipt validation before checking the supplied Sandbox. | cross-crate Contract and original error rendering | home_attachment_validation carries the exact receipt error and selects the original foreign-Sandbox refusal. | provider::home_volumes::original_claim::tests::original_home_receipt_matches_only_its_admitted_request
    pub fn validate_for(&self, sandbox_id: &str) -> Result<()> {
        use cma_sandbox_contract::home_finality::{
            home_attachment_validation, HomeAttachmentRefusal,
        };
        home_attachment_validation(
            self.receipt.validate_for(&self.request),
            &self.request.sandbox_id,
            sandbox_id,
        )
        .map_err(|error| match error {
            HomeAttachmentRefusal::Receipt(original) => original,
            HomeAttachmentRefusal::ForeignSandbox => {
                invalid("home storage belongs to another sandbox")
            }
        })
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

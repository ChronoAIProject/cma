//! Durable home allocation requests; physical storage belongs to the adapter.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{AdapterError, Result};

pub(crate) mod receipt;
use receipt::{home_receipt_authority, home_receipt_fields_match, HomeAuthorityRefusal, HomeReceiptFields};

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

impl HomeVolumeReceipt {
    // formal: open — Compare the retained native request, exact PVC UID and provider storage reference after the checked receipt and authority mode.
    pub fn validate_for(&self, request: &HomeVolumeRequest) -> Result<()> {
        request.validate()?;
        if !home_receipt_fields_match(
            HomeReceiptFields {
                volume_id: &self.volume_id,
                request_digest: &self.request_sha256,
                storage_reference: &self.storage_reference,
                storage_generation: &self.storage_generation,
            },
            &request.volume_id,
            &request.computed_sha256(),
        ) {
            return Err(invalid(
                "home storage receipt does not match its allocation",
            ));
        }
        let origin = home_receipt_authority(
            request.policy.is_native_vct(),
            self.native_authority.as_deref(),
        )
        .map_err(|refusal| match refusal {
            HomeAuthorityRefusal::MissingNative => invalid("native home authority is missing"),
            HomeAuthorityRefusal::UnexpectedNative => {
                invalid("legacy home cannot change controller ownership mode")
            }
        })?;
        let Some(origin) = origin else {
            return Ok(());
        };
        if origin.claim.request.home != *request
            || origin.pvc_uid != self.storage_generation
            || origin.storage_reference()? != self.storage_reference
        {
            return Err(invalid(
                "native home authority does not match its allocation",
            ));
        }
        Ok(())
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

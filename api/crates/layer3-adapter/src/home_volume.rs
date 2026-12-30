//! Durable home allocation requests; physical storage belongs to the adapter.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{AdapterError, Result};

/// Opaque configured provider scope, captured before any physical allocation.
/// Its digest never exposes provider endpoints or credentials to domain storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct HomeVolumeScope(String);

impl HomeVolumeScope {
    // formal: no decision — Borrow the stored provider scope identifier.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn from_authority(provider: &str, components: &[&str]) -> Result<Self> {
        if !identifier(provider)
            || components.is_empty()
            || components.iter().any(|value| {
                value.is_empty() || value.len() > 8_192 || value.chars().any(char::is_control)
            })
        {
            return Err(invalid("home provider scope is unavailable"));
        }
        let mut digest = Sha256::new();
        digest.update(b"cma-home-provider-scope-v1\0");
        for value in std::iter::once(provider).chain(components.iter().copied()) {
            digest.update((value.len() as u64).to_be_bytes());
            digest.update(value.as_bytes());
        }
        Ok(Self(format!("{:x}", digest.finalize())))
    }

    pub fn validate(&self) -> Result<()> {
        if self.0.len() != 64
            || !self
                .0
                .bytes()
                .all(|value| value.is_ascii_hexdigit() && !value.is_ascii_uppercase())
        {
            return Err(invalid("home provider scope is invalid"));
        }
        Ok(())
    }
}

/// Legacy serialized policies omit the mode, preserving their hashes and routing.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HomeVolumeMode {
    #[default]
    LegacySnapshot,
    NativeVctEmptyV1,
    NativeVctFullHomeV2,
}
impl HomeVolumeMode {
    fn is_legacy(&self) -> bool {
        *self == Self::LegacySnapshot
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeVolumePolicy {
    #[serde(default, skip_serializing_if = "HomeVolumeMode::is_legacy")]
    pub mode: HomeVolumeMode,
    pub storage_class: String,
    pub capacity_gib: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub template_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub template_generation: String,
}

impl HomeVolumePolicy {
    pub fn is_native_vct(&self) -> bool {
        self.mode != HomeVolumeMode::LegacySnapshot
    }

    /// Persisted layout decides the mount, including after a default changes.
    pub fn mounts_full_home(&self) -> bool {
        self.mode == HomeVolumeMode::NativeVctFullHomeV2
    }

    pub(crate) fn mount_path<'a>(&self, user_home: &'a str) -> &'a str {
        if self.mounts_full_home() {
            "/home"
        } else {
            user_home
        }
    }

    pub(crate) fn native_layout(&self) -> Option<&'static str> {
        match self.mode {
            HomeVolumeMode::LegacySnapshot => None,
            HomeVolumeMode::NativeVctEmptyV1 => Some("native-vct-empty-v1"),
            HomeVolumeMode::NativeVctFullHomeV2 => Some("native-vct-full-home-v2"),
        }
    }

    pub fn validate(&self) -> Result<()> {
        if !(1..=1_024).contains(&self.capacity_gib)
            || !identifier(&self.storage_class)
            || match self.mode {
                HomeVolumeMode::LegacySnapshot => {
                    !identifier(&self.template_name) || !identifier(&self.template_generation)
                }
                HomeVolumeMode::NativeVctEmptyV1 | HomeVolumeMode::NativeVctFullHomeV2 => {
                    !self.template_name.is_empty() || !self.template_generation.is_empty()
                }
            }
        {
            return Err(invalid("home storage policy is invalid"));
        }
        Ok(())
    }
}

/// Must be recorded before allocation. A retry keeps the same identity and policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeVolumeRequest {
    pub volume_id: String,
    pub sandbox_id: String,
    pub policy: HomeVolumePolicy,
    /// Recorded before allocation; absent historical requests belong to the
    /// original local store, never whichever provider is the current default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<HomeVolumeScope>,
}

impl HomeVolumeRequest {
    pub fn validate(&self) -> Result<()> {
        self.policy.validate()?;
        if let Some(scope) = &self.scope {
            scope.validate()?;
        }
        if !identifier(&self.volume_id) || !identifier(&self.sandbox_id) {
            return Err(invalid("home allocation lineage is invalid"));
        }
        Ok(())
    }

    pub fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        digest.update(b"cma-home-volume-v1\0");
        for value in [
            &self.volume_id,
            &self.sandbox_id,
            &self.policy.storage_class,
            &self.policy.template_name,
            &self.policy.template_generation,
        ] {
            digest.update((value.len() as u64).to_be_bytes());
            digest.update(value.as_bytes());
        }
        digest.update(self.policy.capacity_gib.to_be_bytes());
        // Preserve every historical request digest exactly when scope is absent.
        if let Some(scope) = &self.scope {
            digest.update(b"cma-home-request-scope-v1\0");
            digest.update(scope.0.as_bytes());
        }
        match self.policy.mode {
            HomeVolumeMode::LegacySnapshot => {}
            HomeVolumeMode::NativeVctEmptyV1 => digest.update(b"cma-native-vct-empty-v1\0"),
            HomeVolumeMode::NativeVctFullHomeV2 => digest.update(b"cma-native-vct-full-home-v2\0"),
        }
        format!("{:x}", digest.finalize())
    }
}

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
    pub fn validate_for(&self, request: &HomeVolumeRequest) -> Result<()> {
        request.validate()?;
        if self.volume_id != request.volume_id
            || self.request_sha256 != request.computed_sha256()
            || !identifier(&self.storage_reference)
            || !identifier(&self.storage_generation)
        {
            return Err(invalid(
                "home storage receipt does not match its allocation",
            ));
        }
        if request.policy.is_native_vct() {
            let origin = self
                .native_authority
                .as_deref()
                .ok_or_else(|| invalid("native home authority is missing"))?;
            if origin.claim.request.home != *request
                || origin.pvc_uid != self.storage_generation
                || origin.storage_reference()? != self.storage_reference
            {
                return Err(invalid(
                    "native home authority does not match its allocation",
                ));
            }
        } else if self.native_authority.is_some() {
            return Err(invalid(
                "legacy home cannot change controller ownership mode",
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

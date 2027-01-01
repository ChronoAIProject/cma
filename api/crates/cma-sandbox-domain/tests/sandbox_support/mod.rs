//! A Sandbox with a simple provider, for tests of the methods on the whole record.
use cma_runtime_wire::home_snapshot::{
    HomeSnapshotPolicy, HomeSnapshotReceipt, HomeSnapshotRequest,
};
use cma_runtime_wire::home_snapshot_export::{
    HomeSnapshotConversationIdentity, HomeSnapshotExportPolicy, HomeSnapshotExportReceipt,
    HomeSnapshotExportRequest,
};
use cma_runtime_wire::home_volume::{
    HomeVolumeAttachment, HomeVolumeAuthority, HomeVolumePolicy, HomeVolumeReceipt,
    HomeVolumeRequest,
};
use cma_sandbox_contract::home_snapshot_job::{
    HomeSnapshotExportJobReceipt, HomeSnapshotExportJobRequest, HomeSnapshotJobPolicy,
};
use cma_sandbox_contract::home_snapshot_view::HomeSnapshotViewReceipt;
use cma_sandbox_contract::native_authority::ClaimField;
use cma_sandbox_contract::native_pool::CleanupRequest;
use cma_sandbox_domain::home::SandboxHome;
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::sandbox::Sandbox;
use cma_types::SandboxId;
use serde_json::json;

pub const CREATED: &str = "2026-01-02T03:00:00Z";
pub const UPDATED: &str = "2026-01-02T03:04:05Z";

/// A provider that accepts a receipt of its own request and never takes snapshots.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Provider(HomeVolumeRequest);

type Origin = cma_runtime_wire::agent_sandbox::pool::home_origin::NativePoolHomeOrigin<Provider>;

impl HomeVolumeAuthority for Provider {
    type Error = &'static str;

    fn home_request(&self) -> &HomeVolumeRequest {
        &self.0
    }

    fn validate_receipt(
        receipt: &HomeVolumeReceipt<Self>,
        request: &HomeVolumeRequest,
    ) -> Result<(), Self::Error> {
        if receipt.volume_id == request.volume_id
            && receipt.request_sha256 == request.computed_sha256()
        {
            Ok(())
        } else {
            Err("receipt")
        }
    }

    /// Without a storage generation the identity is unknown.
    fn attachment_identity(attachment: &HomeVolumeAttachment<Self>) -> Result<String, Self::Error> {
        if attachment.receipt.storage_generation.is_empty() {
            return Err("identity");
        }
        Ok(format!("{:-<43}", attachment.request.volume_id))
    }

    fn validate_attachment(
        attachment: &HomeVolumeAttachment<Self>,
        sandbox_id: &str,
    ) -> Result<(), Self::Error> {
        if attachment.request.sandbox_id == sandbox_id {
            Ok(())
        } else {
            Err("attachment")
        }
    }

    fn validate_origin(
        _: &Origin,
        _: &str,
        _: &str,
        _: &HomeVolumeRequest,
    ) -> Result<(), Self::Error> {
        Err("origin")
    }

    fn storage_reference(_: &Origin) -> Result<String, Self::Error> {
        Err("origin")
    }
}

impl CleanupRequest for Provider {
    type Error = &'static str;

    fn validate_request(&self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn authority_fields(&self) -> Vec<ClaimField<'_>> {
        vec![ClaimField::Text(&self.0.volume_id)]
    }

    fn rejected(detail: &'static str) -> Self::Error {
        detail
    }
}

impl HomeSnapshotPolicy for Provider {
    fn validate_snapshot(_: &HomeSnapshotRequest<Self>) -> Result<(), Self::Error> {
        Err("snapshot")
    }

    fn snapshot_digest(_: &HomeSnapshotRequest<Self>) -> String {
        String::new()
    }

    fn validate_snapshot_receipt(
        _: &HomeSnapshotReceipt,
        _: &HomeSnapshotRequest<Self>,
    ) -> Result<(), Self::Error> {
        Err("snapshot")
    }
}

impl HomeSnapshotExportPolicy for Provider {
    fn capture_seconds(_: &HomeSnapshotExportRequest<Self>) -> Result<u64, Self::Error> {
        Err("export")
    }

    fn validate_export(_: &HomeSnapshotExportRequest<Self>) -> Result<(), Self::Error> {
        Err("export")
    }

    fn validate_conversation_set(
        _: &[HomeSnapshotConversationIdentity],
    ) -> Result<(), Self::Error> {
        Err("export")
    }

    fn export_digest(_: &HomeSnapshotExportRequest<Self>) -> Result<String, Self::Error> {
        Err("export")
    }

    fn validate_export_receipt(
        _: &HomeSnapshotExportReceipt,
        _: &HomeSnapshotExportRequest<Self>,
    ) -> Result<(), Self::Error> {
        Err("export")
    }
}

impl HomeSnapshotJobPolicy for Provider {
    fn validate_view(
        _: &HomeSnapshotViewReceipt,
        _: &HomeSnapshotExportRequest<Self>,
    ) -> Result<(), Self::Error> {
        Err("job")
    }

    fn validate_job(_: &HomeSnapshotExportJobRequest<Self>) -> Result<(), Self::Error> {
        Err("job")
    }

    fn validate_job_image(_: &str) -> Result<(), Self::Error> {
        Err("job")
    }

    fn job_digest(_: &HomeSnapshotExportJobRequest<Self>) -> Result<String, Self::Error> {
        Err("job")
    }

    fn validate_job_receipt(
        _: &HomeSnapshotExportJobReceipt,
        _: &HomeSnapshotExportJobRequest<Self>,
    ) -> Result<(), Self::Error> {
        Err("job")
    }
}

/// An active Sandbox at revision 7 with a runtime of generation 1 and its own home.
pub fn sandbox() -> Sandbox<Provider> {
    let id = SandboxId("sandbox-a".into());
    let mut home = SandboxHome::reserve(
        &id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "storage".into(),
            capacity_gib: 8,
            template_name: "seed".into(),
            template_generation: "seed-1".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "home-a".into(),
        storage_generation: "volume-a".into(),
    })
    .unwrap();
    let mut sandbox: Sandbox<Provider> = serde_json::from_value(json!({
        "id": id, "owner": "owner-a", "name": "research", "origin": cma_sandbox_domain::sandbox_origin::SandboxOrigin::Manual,
        "profile": {
            "id": "profile-a", "revision": 1, "digest": "a".repeat(64),
            "content": {
                "cpu_millis": 1000, "memory_mib": 2048, "nyxid_services": [],
                "agent_provider": cma_sandbox_contract::provider_selection::AgentProvider::default(),
                "model_access": cma_sandbox_domain::profiles::ModelAccess::ChronoaiManaged, "max_workspaces": 1,
                "max_agents_per_workspace": 1, "workspace_profiles": [],
                "software_install_commands": [], "environment_variables": [],
            },
        },
        "status": "active",
        "credential": {
            "key_generation": 1, "delivered": true, "revoke_debt": [], "sign_in": cma_sandbox_domain::credential::SandboxSignInState::NotRequired,
            "current": {
                "generation": 1, "provider_key_id": "key-a", "provider_state_version": 1,
                "issued_at": CREATED, "expires_at": "2026-01-03T03:00:00Z",
                "grant_fingerprint": "b".repeat(64),
            },
        },
        "work": cma_sandbox_domain::provision::SandboxWorkState::settled(UPDATED.into()),
        "limits": { "max_workspaces": 1, "max_agents_per_workspace": 1 },
        "last_activity_at": UPDATED, "created_at": CREATED, "updated_at": UPDATED, "revision": 7,
    }))
    .unwrap();
    sandbox.runtime = Some(RuntimeBinding {
        runtime_id: "runtime-a".into(),
        runtime_version: "image-1".into(),
        provision_generation: Some(1),
        boot_id: None,
        bound_at: CREATED.into(),
    });
    sandbox.lifecycle.home = Some(Box::new(home));
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.validate().unwrap();
    sandbox
}

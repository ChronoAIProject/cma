use layer3_adapter::{CheckpointReceipt, ConversationSnapshot, WriterState};
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope};
use sha2::{Digest, Sha256};

use crate::ids::{AgentId, SandboxId, SandboxProfileId, SubjectId};
use crate::profiles::{AgentProvider, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot};

use super::lifecycle::{ActiveOpLease, MajorOpKind};
use super::*;

pub(super) const NOW: &str = "2026-09-05T00:30:01Z";
pub(super) const IDLE_AT: &str = "2026-09-05T00:15:00Z";

pub fn sandbox() -> Sandbox {
    Sandbox {
        id: SandboxId("sbx_lifecycle".into()),
        owner: SubjectId("owner".into()),
        name: "lifecycle".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_lifecycle".into()),
            revision: 3,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                service_scopes: vec![],
                agent_provider: AgentProvider::default(),
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 4,
                max_agents_per_workspace: 4,
                workspace_profiles: vec![],
                software_install_commands: vec!["install-once".into()],
                environment_variables: vec![],
            },
        },
        status: SandboxStatus::Active,
        failure: None,
        runtime: Some(RuntimeBinding {
            boot_id: None,
            runtime_id: "runtime-old".into(),
            runtime_version: "image-v1".into(),
            provision_generation: None,
            bound_at: "2026-09-05T00:00:00Z".into(),
        }),
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: Vec::new(),
            service_scope: None,
            reaches: vec![],
            key_generation: 1,
            delivered: true,
            current: Some(SandboxCredentialAuthority {
                generation: 1,
                provider_key_id: "provider-key".into(),
                provider_state_version: 1,
                issued_at: "2026-09-05T00:00:00Z".into(),
                expires_at: "2026-09-06T00:00:00Z".into(),
                grant_fingerprint: "b".repeat(64),
            }),
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(NOW.into()),
        limits: SandboxLimits {
            max_workspaces: 4,
            max_agents_per_workspace: 4,
        },
        lifecycle: Default::default(),
        last_activity_at: IDLE_AT.into(),
        created_at: "2026-09-05T00:00:00Z".into(),
        updated_at: IDLE_AT.into(),
        retired_at: None,
        purge_after: None,
        revision: 7,
    }
}

#[cfg(test)]
pub(crate) use super::command_test_support::retained_agent as agent;

#[cfg(test)]
pub(super) fn log(agent_id: &str, seq: u64, appended_at: &str) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: AgentId(agent_id.into()),
        seq,
        appended_at: appended_at.into(),
        kind: AgentLogKind::AgentMessage {
            content: "private transcript content".into(),
        },
    }
}

pub fn checkpoint(epoch: u64, sealed_at: &str) -> SandboxCheckpointRef {
    let archive = format!("conversation-{epoch}").into_bytes();
    let archive_sha256 = format!("{:x}", Sha256::digest(&archive));
    let capture = SandboxCheckpointConversation::new(
        AgentId("agt_a".into()),
        "conversation-a",
        ConversationSnapshot {
            conversation_id: "conversation-a".into(),
            archive_sha256,
            archive,
        },
    )
    .unwrap();
    SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch,
            object_reference: format!("checkpoints/sandbox-{epoch}.tar.zst"),
            sha256: format!("{epoch:064x}"),
            writers: WriterState::Resumed,
        },
        &[capture],
        sealed_at,
    )
    .unwrap()
}

pub fn retained_launch_home(id: &SandboxId) -> SandboxHome {
    let mut home = SandboxHome::reserve(
        id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 8,
            template_name: "fixture-template".into(),
            template_generation: "fixture-seed".into(),
        },
    )
    .unwrap();
    home.request.scope = Some(HomeVolumeScope::from_authority("fixture", &["launch"]).unwrap());
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-home".into(),
        storage_generation: "fixture-home-generation".into(),
    })
    .unwrap();
    home
}

pub fn lease(
    previous: Option<&ActiveOpLease>,
    id: &str,
    kind: MajorOpKind,
    at: &str,
) -> ActiveOpLease {
    let now_ms = i64::try_from(crate::seconds_from_rfc3339(at).unwrap())
        .unwrap()
        .checked_mul(1_000)
        .unwrap();
    ActiveOpLease::successor(previous, id.into(), kind, "test-member".into(), now_ms).unwrap()
}

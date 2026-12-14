//! Observe one verified persistent runtime without disclosing credentials or file contents.

use crate::{AdapterError, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeStatusRequest {
    pub sandbox_id: String,
    pub generation: u64,
    pub home_identity: String,
}

impl RuntimeStatusRequest {
    pub fn validate(&self) -> Result<()> {
        if self.sandbox_id.is_empty()
            || self.sandbox_id.len() > 256
            || self.sandbox_id.trim() != self.sandbox_id
            || self.sandbox_id.chars().any(char::is_control)
            || self.generation == 0
            || !valid_home_identity(&self.home_identity)
        {
            return Err(AdapterError::Rejected(
                "runtime status identity is invalid".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeStatus {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_browser: bool,
    /// Runtime supports descriptor-confined management of the complete persistent home.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_filesystem: bool,
    /// Exact owner uploads can be published under the complete persistent home.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_attachment_upload: bool,
    /// Absent on retained supervisors that predate the additive operation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_skill_install: bool,
    /// Fenced replacement of a proved previous installation. Negotiated on status reads.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_skill_upgrade: bool,
    /// Managed model selection can resolve current catalogue aliases.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_model_catalog: bool,
    /// The identified supervisor can install a generation-bound GitHub route.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exact_github_credential_route: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub github_repository_scope: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub github_public_only: bool,
    pub sandbox_id: String,
    pub generation: u64,
    pub home_identity: String,
    /// Changes on every supervisor process start, including a replacement behind the same handle.
    pub boot_id: String,
    pub installation_ready: bool,
    pub credential_ready: bool,
    pub restore_pending: bool,
    pub agent_processes: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_watermark: Option<crate::owner_protocol::SandboxOwnerWatermark>,
}

impl RuntimeStatus {
    /// Pin the exact boot and home before authorizing a slot mutation.
    pub fn ready_process_identity(&self) -> Result<crate::wire::v4::RuntimeIdentity> {
        let runtime = RuntimeStatusRequest {
            sandbox_id: self.sandbox_id.clone(),
            generation: self.generation,
            home_identity: self.home_identity.clone(),
        };
        self.validate_for(&runtime)?;
        if !self.installation_ready || !self.credential_ready || self.restore_pending {
            return Err(AdapterError::Unavailable(
                "agent_process_restart_runtime_unready".into(),
            ));
        }
        Ok(crate::wire::v4::RuntimeIdentity {
            sandbox_id: runtime.sandbox_id,
            generation: runtime.generation,
            home_identity: runtime.home_identity,
            boot_id: self.boot_id.clone(),
        })
    }

    pub fn validate_for(&self, request: &RuntimeStatusRequest) -> Result<()> {
        request.validate()?;
        if self.sandbox_id != request.sandbox_id
            || self.generation != request.generation
            || self.home_identity != request.home_identity
            || self.boot_id.len() != 32
            || !self
                .boot_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || (self.installation_ready && self.restore_pending)
            || (self.credential_ready && !self.installation_ready && !self.restore_pending)
            || (self.agent_processes != 0 && !self.installation_ready)
            || self.agent_processes > 16
        {
            return Err(AdapterError::Rejected(
                "runtime status does not prove the requested identity".into(),
            ));
        }
        Ok(())
    }
}

pub fn valid_home_identity(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;

    #[test]
    fn process_identity_requires_ready_credentials_and_exact_boot() {
        let requested = RuntimeStatusRequest {
            sandbox_id: "sandbox".into(),
            generation: 7,
            home_identity: "a".repeat(43),
        };
        let mut status: RuntimeStatus = serde_json::from_value(serde_json::json!({
            "sandbox_id": "sandbox", "generation": 7,
            "home_identity": "a".repeat(43), "boot_id": "b".repeat(32),
            "installation_ready": true, "credential_ready": false,
            "restore_pending": false, "agent_processes": 0
        }))
        .unwrap();
        assert!(matches!(
            status.ready_process_identity(),
            Err(AdapterError::Unavailable(_))
        ));
        status.credential_ready = true;
        let identity = crate::wire::v4::RuntimeIdentity {
            sandbox_id: requested.sandbox_id,
            generation: requested.generation,
            home_identity: requested.home_identity,
            boot_id: "b".repeat(32),
        };
        assert_eq!(status.ready_process_identity().unwrap(), identity);
        status.boot_id.clear();
        assert!(matches!(
            status.ready_process_identity(),
            Err(AdapterError::Rejected(_))
        ));
    }

    #[test]
    fn retained_runtime_without_catalogue_capability_stays_readable() {
        let original = serde_json::json!({
            "sandbox_id": "sandbox", "generation": 1,
            "home_identity": "a".repeat(43), "boot_id": "a".repeat(32),
            "installation_ready": true, "credential_ready": true,
            "restore_pending": false, "agent_processes": 0
        });
        let status: RuntimeStatus = serde_json::from_value(original.clone()).unwrap();
        assert!(!status.agent_filesystem);
        assert!(!status.agent_model_catalog);
        assert!(!status.agent_skill_install);
        assert!(!status.agent_skill_upgrade);
        assert!(!status.agent_browser);
        assert!(!status.exact_github_credential_route);
        assert_eq!(serde_json::to_value(status).unwrap(), original);
    }

    #[test]
    fn status_rejects_retired_lifecycle_opt_ins() {
        for field in ["agent_resource_preparation", "agent_process_restart"] {
            let mut old = serde_json::json!({
                "sandbox_id": "sandbox", "generation": 1,
                "home_identity": "a".repeat(43), "boot_id": "a".repeat(32),
                "installation_ready": true, "credential_ready": true,
                "restore_pending": false, "agent_processes": 0,
            });
            old[field] = true.into();
            let error = serde_json::from_value::<RuntimeStatus>(old).unwrap_err();
            assert!(error.to_string().contains("unknown field"));
        }
    }

    #[test]
    fn browser_and_filesystem_capabilities_are_independent() {
        for browser in [false, true] {
            for filesystem in [false, true] {
                let original = serde_json::json!({
                    "sandbox_id": "sandbox", "generation": 1,
                    "home_identity": "a".repeat(43), "boot_id": "a".repeat(32),
                    "installation_ready": true, "credential_ready": true,
                    "restore_pending": false, "agent_processes": 0,
                    "agent_browser": browser,
                    "agent_filesystem": filesystem
                });
                let status: RuntimeStatus = serde_json::from_value(original).unwrap();
                status
                    .validate_for(&RuntimeStatusRequest {
                        sandbox_id: "sandbox".into(),
                        generation: 1,
                        home_identity: "a".repeat(43),
                    })
                    .unwrap();
                let restored: RuntimeStatus =
                    serde_json::from_value(serde_json::to_value(status).unwrap()).unwrap();
                assert_eq!(restored.agent_browser, browser);
                assert_eq!(restored.agent_filesystem, filesystem);
            }
        }
    }
}

/// One direct resource reading from the sandbox supervisor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceReading {
    pub uptime_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_usage_usec: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_millis_limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_bytes_used: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_bytes_limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_bytes_peak: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stall_permille: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ceiling_hits: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allocation_failures: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kills: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub received_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_bytes: Option<u64>,
}

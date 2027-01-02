use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_status_spec.rs");

// Rule — Accept exactly 43 ASCII alphanumeric, hyphen or underscore bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == home_identity_rule(value.spec_bytes())))]
pub fn valid_home_identity(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 43
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == home_identity_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-'),
        )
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

use crate::{AdapterError, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeStatusRequest {
    pub sandbox_id: String,
    pub generation: u64,
    pub home_identity: String,
}

/// Validate the three identity fields of a status request.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures runtime_status_request_rule(sandbox_id@, generation, home_identity.spec_bytes(), result),
))]
pub fn validate_status_request(
    sandbox_id: &str,
    generation: u64,
    home_identity: &str,
) -> std::result::Result<(), &'static str> {
    if !crate::bounded_text::valid(sandbox_id, 256, true)
        || generation == 0
        || !valid_home_identity(home_identity)
    {
        return Err("runtime status identity is invalid");
    }
    Ok(())
}

impl RuntimeStatusRequest {
    // formal: core — Validate the original request identity. | owned rejection message | Pass all three original fields to the identity rule and map its error. | runtime_status::validate_status_request
    pub fn validate(&self) -> Result<()> {
        validate_status_request(&self.sandbox_id, self.generation, &self.home_identity)
            .map_err(|message| AdapterError::Rejected(message.into()))
    }
}

/// Supervisors may advertise additional observations. Only known fields convey capabilities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

mod status_rules;

impl RuntimeStatus {
    // formal: core — Borrow the original identity and observed readiness fields. | owned status | Pass all eight original fields to the checked evidence projection. | runtime_status::status_rules::project_evidence
    fn status_evidence(&self) -> status_rules::StatusEvidence<'_> {
        status_rules::project_evidence(
            (&self.sandbox_id, self.generation, &self.home_identity, &self.boot_id),
            (self.installation_ready, self.credential_ready, self.restore_pending, self.agent_processes),
        )
    }

    /// Pin the exact boot and home before authorizing a slot mutation.
    // formal: core — Return the original ready identity. | owned identity and refusal | Convert the four proved output fields and map the refusal. | runtime_status::status_rules::ready_identity
    pub fn ready_process_identity(&self) -> Result<crate::wire::v4::RuntimeIdentity> {
        let identity =
            status_rules::ready_identity(self.status_evidence()).map_err(status_error)?;
        Ok(crate::wire::v4::RuntimeIdentity {
            sandbox_id: identity.sandbox_id.to_owned(),
            generation: identity.generation,
            home_identity: identity.home_identity.to_owned(),
            boot_id: identity.boot_id.to_owned(),
        })
    }

    // formal: core — Bind the status to the caller's request. | owned rejection message | Borrow the request and observation and map the proved refusal. | runtime_status::status_rules::validate_observation
    pub fn validate_for(&self, request: &RuntimeStatusRequest) -> Result<()> {
        status_rules::validate_observation(
            &request.sandbox_id,
            request.generation,
            &request.home_identity,
            self.status_evidence(),
        )
        .map_err(status_error)
    }
}

// formal: core — Materialize the exact selected Runtime Status error. | owned error strings | Preserve the proved error kind and original message. | runtime_status::status_rules::refusal_message
fn status_error(refusal: status_rules::StatusRefusal) -> AdapterError {
    let (unavailable, message) = status_rules::refusal_message(refusal);
    if unavailable {
        AdapterError::Unavailable(message.into())
    } else {
        AdapterError::Rejected(message.into())
    }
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

    fn original_status() -> serde_json::Value {
        serde_json::json!({
            "sandbox_id": "sandbox", "generation": 1,
            "home_identity": "a".repeat(43), "boot_id": "a".repeat(32),
            "installation_ready": true, "credential_ready": true,
            "restore_pending": false, "agent_processes": 0
        })
    }

    #[test]
    fn retained_runtime_without_catalogue_capability_stays_readable() {
        let original = original_status();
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
    fn unknown_status_fields_grant_no_capabilities_or_ownership() {
        let original = original_status();
        let mut extended = original.clone();
        extended["agent_resource_preparation"] = true.into();
        extended["agent_process_restart"] = true.into();
        extended["future_observation"] =
            serde_json::json!({"agent_filesystem": true, "owner": true});
        let status: RuntimeStatus = serde_json::from_value(extended).unwrap();
        assert_eq!(serde_json::to_value(status).unwrap(), original);
    }

    #[test]
    fn extended_status_still_requires_known_identity_and_strict_owner_evidence() {
        let mut extended = original_status();
        extended["future_observation"] = true.into();
        for (field, value) in [
            ("generation", serde_json::json!("1")),
            ("agent_browser", serde_json::json!(1)),
            ("owner_watermark", serde_json::json!({"owner": true})),
        ] {
            let mut invalid = extended.clone();
            invalid[field] = value;
            assert!(
                serde_json::from_value::<RuntimeStatus>(invalid).is_err(),
                "{field}"
            );
        }
        let mut missing = extended.clone();
        missing.as_object_mut().unwrap().remove("home_identity");
        assert!(serde_json::from_value::<RuntimeStatus>(missing).is_err());
        let status: RuntimeStatus = serde_json::from_value(extended).unwrap();
        let mut receiver = status.ready_process_identity().unwrap();
        let mut watermark =
            serde_json::json!({"receiver": receiver, "record": {"state": "absent"}});
        receiver.generation += 1;
        let request = RuntimeStatusRequest {
            sandbox_id: receiver.sandbox_id.clone(),
            generation: receiver.generation,
            home_identity: receiver.home_identity.clone(),
        };
        assert!(status.validate_for(&request).is_err());
        let mut with_owner = original_status();
        with_owner["owner_watermark"] = watermark.clone();
        let status: RuntimeStatus = serde_json::from_value(with_owner.clone()).unwrap();
        assert!(status
            .owner_watermark
            .unwrap()
            .validate_receiver(&receiver)
            .is_err());
        watermark["record"]["unrecognized_authority"] = true.into();
        with_owner["owner_watermark"] = watermark;
        assert!(serde_json::from_value::<RuntimeStatus>(with_owner).is_err());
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

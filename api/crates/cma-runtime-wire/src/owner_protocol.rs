use serde::{Deserialize, Serialize};
pub const OWNER_PROTOCOL_VERSION: u32 = 1;
pub const OWNER_HEADER: &str = "x-cma-manager-ownership";
/// Starts at the receiver before the manager's subsequent 15-second Mongo
/// renewal. Retained receivers advertising the old 20-second lease are refused.
pub const RECEIVER_LEASE_MS: u64 = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerChallenge {
    pub protocol: u32,
    pub nonce: String,
    pub valid_for_ms: u64,
}
pub const SANDBOX_OWNER_HEADER: &str = "x-cma-sandbox-ownership";
pub const SANDBOX_OWNER_CHALLENGE_PATH: &str = "/runtime/manager-ownership/challenge";
pub const SANDBOX_OWNER_CONFIRM_PATH: &str = "/runtime/manager-ownership/confirm";
pub const SANDBOX_OWNER_WATERMARK_PATH: &str = "/runtime/manager-ownership/watermark";
pub const SANDBOX_OWNER_REVOKE_PATH: &str = "/runtime/manager-ownership/revoke";
mod sandbox_receiver_lease;
#[cfg(verus_keep_ghost)]
pub use sandbox_receiver_lease::{sandbox_receiver_lease_ms, sandbox_receiver_offer_rule};
pub use sandbox_receiver_lease::{
    sandbox_receiver_offer, SandboxReceiverLease, SANDBOX_RECEIVER_LEASE_MS,
    SANDBOX_STARTUP_RECEIVER_HEADER, SANDBOX_STARTUP_RECEIVER_LEASE_MS,
    SANDBOX_STARTUP_RECEIVER_OPT_IN,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransportOwner {
    pub protocol: u32,
    pub agent_id: String,
    pub instance_id: String,
    pub epoch: u64,
}

impl TransportOwner {
    pub fn validate(&self) -> crate::Result<()> {
        if self.protocol != OWNER_PROTOCOL_VERSION
            || self.epoch == 0
            || self.agent_id.is_empty()
            || self.agent_id.len() > 128
            || self.instance_id.is_empty()
            || self.instance_id.len() > 128
        {
            return Err(crate::AdapterError::Rejected(
                "invalid transport ownership token".into(),
            ));
        }
        Ok(())
    }

    pub fn header(&self) -> crate::Result<String> {
        use base64::Engine;
        self.validate()?;
        let bytes = serde_json::to_vec(self)
            .map_err(|_| crate::AdapterError::Rejected("ownership token encoding failed".into()))?;
        Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
    }

    pub fn from_header(value: &str) -> crate::Result<Self> {
        use base64::Engine;
        let invalid = || crate::AdapterError::Rejected("invalid transport ownership header".into());
        if value.len() > 1_024 {
            return Err(invalid());
        }
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(value)
            .map_err(|_| invalid())?;
        let token: Self = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        token.validate()?;
        Ok(token)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerConfirmation {
    pub owner: TransportOwner,
    pub nonce: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerAcknowledgement {
    pub owner: TransportOwner,
    pub protocol: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxTransportOwner {
    pub protocol: u32,
    pub runtime: crate::wire::v4::RuntimeIdentity,
    pub instance_id: String,
    pub epoch: u64,
}

impl SandboxTransportOwner {
    pub fn validate(&self) -> crate::Result<()> {
        if self.protocol != OWNER_PROTOCOL_VERSION
            || self.epoch == 0
            || self.runtime.generation == 0
            || !crate::valid_home_identity(&self.runtime.home_identity)
            || self.runtime.sandbox_id.trim().is_empty()
            || self.runtime.sandbox_id.len() > 256
            || self.runtime.boot_id.trim().is_empty()
            || self.runtime.boot_id.len() > 128
            || self.instance_id.trim().is_empty()
            || self.instance_id.len() > 128
            || [
                &self.runtime.sandbox_id,
                &self.runtime.boot_id,
                &self.instance_id,
            ]
            .iter()
            .any(|value| value.chars().any(char::is_control))
        {
            return Err(crate::AdapterError::Rejected(
                "invalid Sandbox transport ownership token".into(),
            ));
        }
        Ok(())
    }

    pub fn header(&self) -> crate::Result<String> {
        use base64::Engine;
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| {
            crate::AdapterError::Rejected("Sandbox ownership token encoding failed".into())
        })?;
        Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
    }

    pub fn from_header(value: &str) -> crate::Result<Self> {
        use base64::Engine;
        let invalid = || crate::AdapterError::Rejected("invalid Sandbox ownership header".into());
        if value.len() > 2_048 {
            return Err(invalid());
        }
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(value)
            .map_err(|_| invalid())?;
        let owner: Self = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        owner.validate()?;
        Ok(owner)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxOwnerChallenge {
    pub owner: SandboxTransportOwner,
    pub nonce: String,
    pub valid_for_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxOwnerConfirmation {
    pub owner: SandboxTransportOwner,
    pub nonce: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxOwnerAcknowledgement {
    pub owner: SandboxTransportOwner,
}

/// The authenticated receiver identity and the durable owner found on its Home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxOwnerWatermark {
    pub receiver: crate::wire::v4::RuntimeIdentity,
    pub record: SandboxOwnerRecord,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum SandboxOwnerRecord {
    #[serde(deserialize_with = "empty_owner_record")]
    Absent,
    Present {
        owner: SandboxTransportOwner,
        retired: bool,
    },
}

// Serde ignores the remaining fields of an internally tagged unit variant.
fn empty_owner_record<'de, D: serde::Deserializer<'de>>(input: D) -> Result<(), D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Empty {}

    Empty::deserialize(input).map(|_| ())
}

impl SandboxOwnerWatermark {
    pub fn validate_receiver(
        &self,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<()> {
        let invalid = || {
            crate::AdapterError::Rejected(
                "Sandbox ownership watermark names another receiver or Home".into(),
            )
        };
        if &self.receiver != receiver {
            return Err(invalid());
        }
        if let SandboxOwnerRecord::Present { owner, .. } = &self.record {
            owner.validate()?;
            if owner.runtime.sandbox_id != receiver.sandbox_id
                || owner.runtime.home_identity != receiver.home_identity
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

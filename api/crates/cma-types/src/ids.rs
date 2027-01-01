//! Opaque identifiers shared by the retained core foundations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ids_spec.rs");
use serde::{Deserialize, Serialize};

/// Canonical attribution for a deleted person; it never establishes authority.
pub const DELETED_ACCOUNT_SUBJECT: &str = "deleted-account";

macro_rules! string_id {
    ($name:ident, $description:literal) => {
        #[doc = $description]
        #[cfg_attr(verus_keep_ghost, verus_verify)]
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
        #[cfg_attr(not(verus_keep_ghost), serde(transparent))]
        pub struct $name(pub String);

        impl $name {
            /// Wrap an identifier supplied by an authoritative upstream.
            // formal: no decision — Store the supplied identifier text.
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            /// Borrow the underlying identifier.
            // Projection — ID documentation promises an unchanged borrowed identifier.
            #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures id_text(&self.0, r)))]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            // formal: no decision — Render the supplied identifier text.
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

string_id!(SubjectId, "Identifier asserted by the identity provider.");
string_id!(
    ServiceId,
    "Identifier of a service exposed by the identity platform."
);
string_id!(
    SkillId,
    "Identifier of a skill exposed by the skill catalogue."
);

macro_rules! generated_id {
    ($name:ident, $prefix:literal, $description:literal) => {
        #[doc = $description]
        #[cfg_attr(verus_keep_ghost, verus_verify)]
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
        #[cfg_attr(not(verus_keep_ghost), serde(transparent))]
        pub struct $name(pub String);

        impl $name {
            /// Mint a fresh identifier with a resource-specific prefix.
            // formal: no decision — Generate an identifier with the declared prefix.
            pub fn generate() -> Self {
                Self(format!(
                    concat!($prefix, "{}"),
                    uuid::Uuid::new_v4().simple()
                ))
            }

            /// Borrow the underlying identifier.
            // Projection — ID documentation promises an unchanged borrowed identifier.
            #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures id_text(&self.0, r)))]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            // formal: no decision — Render the supplied identifier text.
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

generated_id!(
    SandboxCommandId,
    "scmd_",
    "Identifier of a durable Sandbox lifecycle command."
);
generated_id!(SandboxId, "sbx_", "Identifier of a CMA Sandbox.");
generated_id!(WorkspaceId, "wks_", "Identifier of a CMA Workspace.");
generated_id!(WorktreeId, "wkt_", "Identifier of a CMA Worktree.");
generated_id!(AgentId, "agt_", "Identifier of a CMA Agent.");
generated_id!(
    AgentCommandId,
    "cmd_",
    "Identifier of a durable Agent command."
);
generated_id!(
    AgentResponseId,
    "resp_",
    "Identifier of a durable Agent response."
);
generated_id!(AgentProfileId, "agp_", "Identifier of an Agent Profile.");
generated_id!(
    WorkspaceProfileId,
    "wkp_",
    "Identifier of a Workspace Profile."
);
generated_id!(SandboxProfileId, "sbp_", "Identifier of a Sandbox Profile.");
generated_id!(TriggerId, "trg_", "Identifier of a CMA Trigger.");
generated_id!(
    PublicTriggerId,
    "pub_",
    "Stable public identifier of a CMA Trigger."
);
generated_id!(PlacementId, "plc_", "Identifier of a Trigger placement.");
generated_id!(LaunchId, "lch_", "Identifier of a Trigger Launch.");
generated_id!(
    GuildShareId,
    "gsh_",
    "Lasting identifier of one Agent shared with one Guild workspace."
);
generated_id!(
    GuildLaunchGrantId,
    "ggr_",
    "Identifier of one owner decision to let Guild start a shared Agent."
);
generated_id!(
    GuildLaunchUseId,
    "glu_",
    "Identifier of one attempt by Guild to start a shared Agent."
);
generated_id!(
    ServiceHandoffId,
    "hnd_",
    "Identifier of a service-connection handoff."
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_account_subject_keeps_the_persisted_wire_value() {
        assert_eq!(DELETED_ACCOUNT_SUBJECT, "deleted-account");
        let subject = SubjectId::new(crate::DELETED_ACCOUNT_SUBJECT);
        assert_eq!(subject.as_str(), DELETED_ACCOUNT_SUBJECT);
        assert_eq!(
            serde_json::to_string(&subject).unwrap(),
            "\"deleted-account\""
        );
    }

    #[test]
    fn identifiers_keep_their_type_and_wire_value() {
        let subject = SubjectId::new("subject-a");
        let service = ServiceId::new("api-github");
        let skill = SkillId::new("lean-research");

        assert_eq!(subject.as_str(), "subject-a");
        assert_eq!(service.to_string(), "api-github");
        assert_eq!(serde_json::to_string(&skill).unwrap(), "\"lean-research\"");
    }

    #[test]
    fn generated_resource_identifiers_use_distinct_prefixes() {
        assert!(SandboxId::generate().as_str().starts_with("sbx_"));
        assert!(WorkspaceId::generate().as_str().starts_with("wks_"));
        assert!(WorktreeId::generate().as_str().starts_with("wkt_"));
        assert!(AgentId::generate().as_str().starts_with("agt_"));
        assert!(AgentProfileId::generate().as_str().starts_with("agp_"));
        assert!(WorkspaceProfileId::generate().as_str().starts_with("wkp_"));
        assert!(SandboxProfileId::generate().as_str().starts_with("sbp_"));
        assert!(TriggerId::generate().as_str().starts_with("trg_"));
        assert!(PublicTriggerId::generate().as_str().starts_with("pub_"));
        assert!(PlacementId::generate().as_str().starts_with("plc_"));
        assert!(LaunchId::generate().as_str().starts_with("lch_"));
        assert!(ServiceHandoffId::generate().as_str().starts_with("hnd_"));
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SubjectId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SubjectId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ServiceId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ServiceId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SkillId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SkillId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SandboxCommandId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SandboxCommandId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SandboxId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SandboxId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WorkspaceId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WorkspaceId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WorktreeId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WorktreeId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentCommandId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentCommandId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentResponseId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentResponseId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentProfileId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentProfileId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WorkspaceProfileId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WorkspaceProfileId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SandboxProfileId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SandboxProfileId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for TriggerId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for TriggerId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for PublicTriggerId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for PublicTriggerId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for PlacementId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for PlacementId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for LaunchId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for LaunchId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for GuildShareId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for GuildShareId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for GuildLaunchGrantId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for GuildLaunchGrantId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for GuildLaunchUseId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for GuildLaunchUseId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ServiceHandoffId { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ServiceHandoffId { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }

//! Opaque identifiers shared by the retained core foundations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ids_spec.rs");
use serde::{Deserialize, Serialize};

/// Canonical attribution for a deleted person; it never establishes authority.
pub const DELETED_ACCOUNT_SUBJECT: &str = "deleted-account";

// Rule — Borrow the complete original identifier text.
#[expect(clippy::ptr_arg, reason = "the proof relates the borrowed text to the original stored String")]
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures id_text(stored, r)))]
pub(crate) fn borrow_identifier_text(stored: &String) -> &str {
    stored.as_str()
}

macro_rules! string_id {
    ($name:ident, $description:literal) => {
        #[doc = $description]
        #[cfg_attr(verus_keep_ghost, verus_verify)]
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
        #[cfg_attr(not(verus_keep_ghost), serde(transparent))]
        pub struct $name(pub String);

        impl $name {
            /// Borrow the underlying identifier.
            // Rule — ID documentation promises an unchanged borrowed identifier.
            #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures id_text(&self.0, r)))]
            pub fn as_str(&self) -> &str {
                borrow_identifier_text(&self.0)
            }
        }

        impl std::fmt::Display for $name {
            // formal: core — Render the supplied identifier text. | ids::borrow_identifier_text
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(borrow_identifier_text(&self.0))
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

impl SubjectId {
    /// Wrap an identifier supplied by an authoritative upstream.
    // formal: core — Wrap the supplied conversion to String as SubjectId. | ids::SubjectId::from_text
    pub fn new(value: impl Into<String>) -> Self {
        Self::from_text(value.into())
    }

    /// Wrap the supplied owned identifier text.
    // Rule — Store the complete original text in the identifier.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_identifier_text_rule(subject_text, result.0)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn from_text(subject_text: String) -> Self {
        Self(subject_text)
    }
}

impl ServiceId {
    /// Wrap an identifier supplied by an authoritative upstream.
    // formal: core — Wrap the supplied conversion to String as ServiceId. | ids::ServiceId::from_text
    pub fn new(value: impl Into<String>) -> Self {
        Self::from_text(value.into())
    }

    /// Wrap the supplied owned identifier text.
    // Rule — Store the complete original text in the identifier.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_identifier_text_rule(service_text, result.0)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn from_text(service_text: String) -> Self {
        Self(service_text)
    }
}

impl SkillId {
    /// Wrap an identifier supplied by an authoritative upstream.
    // formal: core — Wrap the supplied conversion to String as SkillId. | ids::SkillId::from_text
    pub fn new(value: impl Into<String>) -> Self {
        Self::from_text(value.into())
    }

    /// Wrap the supplied owned identifier text.
    // Rule — Store the complete original text in the identifier.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_identifier_text_rule(skill_text, result.0)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn from_text(skill_text: String) -> Self {
        Self(skill_text)
    }
}

/// Assemble a generated identifier from the resource prefix and rendered UUID.
// Rule — Append the complete generated suffix to the original resource prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures generated_identifier_text_rule(prefix, suffix, result)))]
pub fn generated_identifier_text(prefix: &str, suffix: &str) -> String {
    let mut result = String::new();
    result.push_str(prefix);
    result.push_str(suffix);
    result
}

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
            // formal: core — Generate an identifier with the declared prefix. | ids::generated_identifier_text
            pub fn generate() -> Self {
                let mut buffer = uuid::Uuid::encode_buffer();
                let value = uuid::Uuid::new_v4();
                // uuid 1.28 Simple::encode_lower writes the same simple lowercase form as Display.
                let suffix = value.simple().encode_lower(&mut buffer);
                Self(generated_identifier_text($prefix, suffix))
            }

            /// Borrow the underlying identifier.
            // Rule — ID documentation promises an unchanged borrowed identifier.
            #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures id_text(&self.0, r)))]
            pub fn as_str(&self) -> &str {
                borrow_identifier_text(&self.0)
            }
        }

        impl std::fmt::Display for $name {
            // formal: core — Render the supplied identifier text. | ids::borrow_identifier_text
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(borrow_identifier_text(&self.0))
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

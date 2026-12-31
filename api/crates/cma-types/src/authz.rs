//! Identity-platform authorization projected into core capabilities.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authz_spec.rs");
mod permissions;
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{CoreError, SubjectId};

/// A distinct action the core can be asked to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Capability {
    /// Provision a new Sandbox directly.
    CreateSandbox,
    /// Read and operate Sandboxes owned by the caller.
    UseOwnSandboxes,
    /// Delete a Sandbox owned by the caller.
    DeleteOwnSandbox,
    /// Author and revise Profiles owned by the caller.
    ManageOwnProfiles,
    /// Create and manage external Bots owned by the caller.
    ManageOwnBots,
    /// Publish Triggers owned by the caller.
    PublishTriggers,
    /// Launch a published Trigger into the caller's own resources.
    LaunchTriggers,
    /// Read every Sandbox regardless of owner.
    ReadAllSandboxes,
    /// Retire or otherwise control a Sandbox regardless of owner.
    ControlAnySandbox,
    /// Read the provider runtime inventory.
    ReadRuntimeInventory,
    /// Read durable resource event logs.
    ReadEventLog,
    /// Read deployment-wide activity records.
    ReadActivityLog,
    /// Read the deployment user directory.
    ReadUserDirectory,
    /// Read and change deployment-owned settings.
    ConfigurePlatform,
    /// Manage opaque CMA event-gateway channel records.
    ManageGatewayRecords,
    /// Manage externally provisioned environments and conversations.
    ManageProviderBindings,
    /// Operate only conversations selected by verified binding-key authority.
    UseBindingConversations,
}

/// A closed set of capabilities established by the authentication boundary.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(transparent))]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Authorization(BTreeSet<Capability>);

impl Authorization {
    /// An authorization that grants nothing.
    // Projection — Start with no capabilities.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures grants_nothing(granted_set(&r))))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn none() -> Self {
        Self(BTreeSet::new())
    }

    /// Build an authorization from verified capabilities.
    // formal: core — Forward every capability to the verified grant fold and retain the decoded set. | generic IntoIterator and BTreeSet | Collect exactly the decoded prefix with the standard ordered-set constructor. | authz::permissions::grant_values
    pub fn new(capabilities: impl IntoIterator<Item = Capability>) -> Self {
        let values = permissions::grant_values(capabilities.into_iter());
        Self(values.as_slice().iter().copied().collect())
    }

    /// Whether this authority contains a capability.
    // formal: core — Check membership of the requested capability. | authz::permissions::allows
    pub fn allows(&self, capability: Capability) -> bool {
        let values = self.values();
        permissions::allows(values.as_slice(), capability)
    }

    /// Refuse unless a capability is present.
    // formal: core — Grant a present capability and return Forbidden for any missing one. | authz::permissions::require
    pub fn require(&self, capability: Capability) -> Result<(), CoreError> {
        let values = self.values();
        permissions::require(values.as_slice(), capability)
    }

    // formal: core — Copy only the retained grants into a fixed buffer in declaration order. | BTreeSet iterator | Forward the whole ordered set and decode exactly its verified grant mask. | authz::permissions::grant_values
    fn values(&self) -> permissions::GrantValues {
        permissions::grant_values(self.iter())
    }

    /// Iterate over the verified capabilities in stable order.
    // formal: no decision — Copy the stored capabilities in their set iteration order.
    pub fn iter(&self) -> impl Iterator<Item = Capability> + '_ {
        self.0.iter().copied()
    }
}

/// An authenticated subject and the authority verified for this request.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Caller {
    /// Stable identity asserted by the identity provider.
    pub subject: SubjectId,
    /// Capabilities resolved for the request.
    pub authorization: Authorization,
}

impl Caller {
    /// Bind an identity to its verified authority.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures bound(subject, authorization, r)))]
    // Projection — Caller::new binds the subject and authorization without changing either.
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn new(subject: SubjectId, authorization: Authorization) -> Self {
        Self {
            subject,
            authorization,
        }
    }

    /// Refuse unless the caller holds a capability.
    // formal: core — Apply the verified caller authority to one capability, returning Forbidden if absent. | authz::permissions::require
    pub fn require(&self, capability: Capability) -> Result<(), CoreError> {
        self.authorization.require(capability)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authority_is_closed_and_defaults_to_deny() {
        assert_eq!(
            Authorization::none().require(Capability::ConfigurePlatform),
            Err(CoreError::Forbidden)
        );

        let authority = Authorization::new([
            Capability::UseOwnSandboxes,
            Capability::ConfigurePlatform,
            Capability::UseOwnSandboxes,
        ]);
        assert!(authority.allows(Capability::ConfigurePlatform));
        assert_eq!(authority.iter().count(), 2);
    }

    #[test]
    fn generic_authorization_cannot_deserialize_session_deletion_entitlements() {
        let ordinary: Authorization = serde_json::from_str(r#"["use_own_sandboxes"]"#).unwrap();
        assert!(ordinary.allows(Capability::UseOwnSandboxes));
        assert_eq!(
            serde_json::to_value(&ordinary).unwrap(),
            serde_json::json!(["use_own_sandboxes"])
        );
        for input in [
            r#"["delete_own_account"]"#,
            r#"["use_own_sandboxes","delete_own_account"]"#,
        ] {
            assert!(serde_json::from_str::<Authorization>(input).is_err());
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for Capability { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for Capability { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for Authorization { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for Authorization { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }

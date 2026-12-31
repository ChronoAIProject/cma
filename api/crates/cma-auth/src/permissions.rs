//! Translate exact identity-provider permissions into core capabilities.

use cma_types::{Authorization, Capability};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("permissions_spec.rs");

/// Canonical permission strings understood by CMA.
pub mod permission {
    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const SANDBOX_CREATE: &str = "cma:sandbox:create";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const SANDBOX_USE: &str = "cma:sandbox:use";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const SANDBOX_DELETE: &str = "cma:sandbox:delete";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const BOT_MANAGE: &str = "cma:bot:manage";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const PROFILE_MANAGE: &str = "cma:profile:manage";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const TRIGGER_PUBLISH: &str = "cma:trigger:publish";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const TRIGGER_LAUNCH: &str = "cma:trigger:launch";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const ADMIN_SANDBOXES: &str = "cma:admin:sandboxes";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const ADMIN_EVENTS: &str = "cma:admin:events";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const ADMIN_ACTIVITY: &str = "cma:admin:activity";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const ADMIN_USERS: &str = "cma:admin:users";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const ADMIN_CONTROL: &str = "cma:admin:control";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const ADMIN_SETTINGS: &str = "cma:admin:settings";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const PROVIDER_BINDINGS: &str = "cma:provider:bindings";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const GATEWAY_RECORDS: &str = "cma:gateway:records";
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const PROVIDER_WILDCARD: &str = "*";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const PRODUCT_WILDCARD: &str = "cma:*";

#[cfg_attr(verus_keep_ghost, verus_verify)]
const OWN_WORK: [Capability; 7] = [
    Capability::CreateSandbox,
    Capability::UseOwnSandboxes,
    Capability::DeleteOwnSandbox,
    Capability::ManageOwnProfiles,
    Capability::ManageOwnBots,
    Capability::PublishTriggers,
    Capability::LaunchTriggers,
];

// Binding conversation authority is established from custody, never provider RBAC.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const ALL_CAPABILITIES: [Capability; 16] = [
    Capability::CreateSandbox,
    Capability::UseOwnSandboxes,
    Capability::DeleteOwnSandbox,
    Capability::ManageOwnProfiles,
    Capability::ManageOwnBots,
    Capability::PublishTriggers,
    Capability::LaunchTriggers,
    Capability::ReadAllSandboxes,
    Capability::ControlAnySandbox,
    Capability::ReadRuntimeInventory,
    Capability::ReadEventLog,
    Capability::ReadActivityLog,
    Capability::ReadUserDirectory,
    Capability::ConfigurePlatform,
    Capability::ManageGatewayRecords,
    Capability::ManageProviderBindings,
];

/// Translate exact provider grants. Unknown permissions grant nothing.
// formal: core — Trim each provider name, append its proved grants, and convert them into the ordered Authorization set. | permissions::grants_for_permission
pub fn capabilities_from_permissions<S: AsRef<str>>(
    permissions: impl IntoIterator<Item = S>,
) -> Authorization {
    let mut granted = Vec::new();
    for permission in permissions {
        append_permission_grants(&mut granted, permission.as_ref().trim());
    }
    Authorization::new(granted)
}

// Rule — Add exactly the normalized permission's capabilities to the existing grants.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures permission_append_rule(name, old(granted)@, final(granted)@)))]
pub fn append_permission_grants(granted: &mut Vec<Capability>, name: &str) {
    let selected = grants_for_permission(name);
    granted.extend_from_slice(selected);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(granted@ =~= old(granted)@ + selected@);
        assert(granted@.take(old(granted)@.len() as int) =~= old(granted)@);
        assert(granted@.skip(old(granted)@.len() as int) =~= selected@);
    }
}

/// The capabilities associated with one normalized provider permission.
// Rule — Grant precisely the named capability, the two Sandbox read capabilities, the own-work set, or the CMA provider set, as appropriate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permission_grants_rule(name, result@)))]
pub fn grants_for_permission(name: &str) -> &'static [Capability] {
    match name {
        value if value == PROVIDER_WILDCARD => &OWN_WORK,
        value if value == PRODUCT_WILDCARD => &ALL_CAPABILITIES,
        value if value == permission::SANDBOX_CREATE => &[Capability::CreateSandbox],
        value if value == permission::SANDBOX_USE => &[Capability::UseOwnSandboxes],
        value if value == permission::SANDBOX_DELETE => &[Capability::DeleteOwnSandbox],
        value if value == permission::BOT_MANAGE => &[Capability::ManageOwnBots],
        value if value == permission::PROFILE_MANAGE => &[Capability::ManageOwnProfiles],
        value if value == permission::TRIGGER_PUBLISH => &[Capability::PublishTriggers],
        value if value == permission::TRIGGER_LAUNCH => &[Capability::LaunchTriggers],
        value if value == permission::ADMIN_SANDBOXES => &[
            Capability::ReadAllSandboxes,
            Capability::ReadRuntimeInventory,
        ],
        value if value == permission::ADMIN_EVENTS => &[Capability::ReadEventLog],
        value if value == permission::ADMIN_ACTIVITY => &[Capability::ReadActivityLog],
        value if value == permission::ADMIN_USERS => &[Capability::ReadUserDirectory],
        value if value == permission::ADMIN_CONTROL => &[Capability::ControlAnySandbox],
        value if value == permission::ADMIN_SETTINGS => &[Capability::ConfigurePlatform],
        value if value == permission::PROVIDER_BINDINGS => &[Capability::ManageProviderBindings],
        value if value == permission::GATEWAY_RECORDS => &[Capability::ManageGatewayRecords],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_permissions_are_additive_and_unknown_names_deny() {
        let authority = capabilities_from_permissions([
            permission::SANDBOX_USE,
            permission::TRIGGER_LAUNCH,
            permission::ADMIN_ACTIVITY,
            "other-product:admin",
            "cma:sandbox:*",
        ]);
        assert!(authority.allows(Capability::UseOwnSandboxes));
        assert!(authority.allows(Capability::LaunchTriggers));
        assert!(authority.allows(Capability::ReadActivityLog));
        assert_eq!(authority.iter().count(), 3);
    }

    #[test]
    fn bot_management_grants_only_owner_bot_authority() {
        let authority = capabilities_from_permissions([permission::BOT_MANAGE]);
        assert_eq!(
            authority.iter().collect::<Vec<_>>(),
            [Capability::ManageOwnBots]
        );
        assert!(
            !capabilities_from_permissions(["cma:bots:manage", "cma:bot:*"])
                .allows(Capability::ManageOwnBots)
        );
    }

    #[test]
    fn provider_wildcard_stops_at_own_work() {
        let authority = capabilities_from_permissions([PROVIDER_WILDCARD]);
        for capability in OWN_WORK {
            assert!(authority.allows(capability), "missing {capability:?}");
        }
        assert!(!authority.allows(Capability::ReadAllSandboxes));
        assert!(!authority.allows(Capability::ControlAnySandbox));
        assert!(!authority.allows(Capability::ConfigurePlatform));
    }

    #[test]
    fn product_wildcard_reaches_every_cma_capability() {
        let authority = capabilities_from_permissions([PRODUCT_WILDCARD]);
        for capability in ALL_CAPABILITIES {
            assert!(authority.allows(capability), "missing {capability:?}");
        }
        assert_eq!(authority.iter().count(), ALL_CAPABILITIES.len());
        assert!(!authority.allows(Capability::UseBindingConversations));
    }

    #[test]
    fn visitor_role_permissions_are_exactly_non_publishing_own_use() {
        let authority = capabilities_from_permissions([
            permission::TRIGGER_LAUNCH,
            permission::SANDBOX_USE,
            permission::SANDBOX_DELETE,
        ]);
        assert!(authority.allows(Capability::LaunchTriggers));
        assert!(authority.allows(Capability::UseOwnSandboxes));
        assert!(authority.allows(Capability::DeleteOwnSandbox));
        assert!(!authority.allows(Capability::CreateSandbox));
        assert!(!authority.allows(Capability::ManageOwnProfiles));
        assert!(!authority.allows(Capability::PublishTriggers));
    }

    #[test]
    fn sandbox_operator_read_also_reaches_runtime_inventory() {
        let authority = capabilities_from_permissions([permission::ADMIN_SANDBOXES]);
        assert!(authority.allows(Capability::ReadAllSandboxes));
        assert!(authority.allows(Capability::ReadRuntimeInventory));
        assert_eq!(authority.iter().count(), 2);
    }

    #[test]
    fn gateway_record_permission_maps_to_its_dedicated_capability() {
        let authority = capabilities_from_permissions([permission::GATEWAY_RECORDS]);
        assert!(authority.allows(Capability::ManageGatewayRecords));
        assert_eq!(authority.iter().count(), 1);
    }
}

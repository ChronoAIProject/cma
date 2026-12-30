//! Stable wire names for verified CMA authorization capabilities.

use layer2_core::{account_deletion::OwnerSessionAuthority, Caller};

use crate::standing_rules::includes_delete_own_account;
pub use crate::standing_rules::wire_name;

// formal: core — Report the wire names in authorization order and append only the subject-bound owner entitlement. | standing_rules::includes_delete_own_account
pub fn reported(
    caller: &Caller,
    authority: Option<&OwnerSessionAuthority>,
    enabled: bool,
) -> Vec<&'static str> {
    let mut capabilities = caller
        .authorization
        .iter()
        .map(wire_name)
        .collect::<Vec<_>>();
    if includes_delete_own_account(
        &caller.subject,
        authority.map(OwnerSessionAuthority::subject),
        enabled,
    ) {
        capabilities.push("delete_own_account");
    }
    capabilities
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::{Authorization, Capability, SubjectId};

    const ALL: [Capability; 17] = [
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
        Capability::UseBindingConversations,
    ];

    #[test]
    fn every_wire_name_is_distinct() {
        let mut names = ALL.into_iter().map(wire_name).collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ALL.len());
    }

    #[test]
    fn deletion_entitlement_requires_enabled_subject_bound_session_authority() {
        let caller = Caller::new(
            SubjectId::new("owner"),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        let owner = OwnerSessionAuthority::verified_personal(caller.subject.clone());
        let other = OwnerSessionAuthority::verified_personal(SubjectId::new("other"));
        assert_eq!(
            reported(&caller, Some(&owner), true),
            ["use_own_sandboxes", "delete_own_account"]
        );
        for (authority, enabled) in [(None, true), (Some(&other), true), (Some(&owner), false)] {
            assert_eq!(reported(&caller, authority, enabled), ["use_own_sandboxes"]);
        }
        assert_eq!(
            serde_json::to_value(&caller.authorization).unwrap(),
            serde_json::json!(["use_own_sandboxes"])
        );
    }

    #[test]
    fn reported_authority_is_stable_and_exact() {
        let authority = Authorization::new([
            Capability::ReadUserDirectory,
            Capability::UseOwnSandboxes,
            Capability::LaunchTriggers,
        ]);
        assert_eq!(
            reported(&Caller::new(SubjectId::new("owner"), authority), None, true),
            [
                "use_own_sandboxes",
                "launch_triggers",
                "read_user_directory"
            ]
        );
    }
}

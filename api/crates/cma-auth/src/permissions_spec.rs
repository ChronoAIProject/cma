verus! {

pub open spec fn personal_capability(capability: Capability) -> bool {
    matches!(
        capability,
        Capability::CreateSandbox
            | Capability::UseOwnSandboxes
            | Capability::DeleteOwnSandbox
            | Capability::ManageOwnProfiles
            | Capability::ManageOwnBots
            | Capability::PublishTriggers
            | Capability::LaunchTriggers
    )
}

pub open spec fn named_permission(capability: Capability, name: &str) -> bool {
    match capability {
        Capability::CreateSandbox => name@ =~= "cma:sandbox:create"@,
        Capability::UseOwnSandboxes => name@ =~= "cma:sandbox:use"@,
        Capability::DeleteOwnSandbox => name@ =~= "cma:sandbox:delete"@,
        Capability::ManageOwnBots => name@ =~= "cma:bot:manage"@,
        Capability::ManageOwnProfiles => name@ =~= "cma:profile:manage"@,
        Capability::PublishTriggers => name@ =~= "cma:trigger:publish"@,
        Capability::LaunchTriggers => name@ =~= "cma:trigger:launch"@,
        Capability::ReadAllSandboxes | Capability::ReadRuntimeInventory => {
            name@ =~= "cma:admin:sandboxes"@
        }
        Capability::ReadEventLog => name@ =~= "cma:admin:events"@,
        Capability::ReadActivityLog => name@ =~= "cma:admin:activity"@,
        Capability::ReadUserDirectory => name@ =~= "cma:admin:users"@,
        Capability::ControlAnySandbox => name@ =~= "cma:admin:control"@,
        Capability::ConfigurePlatform => name@ =~= "cma:admin:settings"@,
        Capability::ManageProviderBindings => name@ =~= "cma:provider:bindings"@,
        Capability::ManageGatewayRecords => name@ =~= "cma:gateway:records"@,
        Capability::UseBindingConversations => false,
    }
}

pub open spec fn permission_grants_capability(name: &str, capability: Capability) -> bool {
    named_permission(capability, name)
        || (name@ =~= "*"@ && personal_capability(capability))
        || (name@ =~= "cma:*"@ && capability != Capability::UseBindingConversations)
}

pub open spec fn permission_grants_rule(name: &str, result: &[Capability]) -> bool {
    forall |capability: Capability| #[trigger] result@.contains(capability)
        == permission_grants_capability(name, capability)
}

pub open spec fn permission_append_rule(
    name: &str,
    before: Seq<Capability>,
    after: Seq<Capability>,
) -> bool {
    before.len() <= after.len()
        && after.take(before.len() as int) =~= before
        && forall |capability: Capability| #[trigger] after.skip(before.len() as int).contains(capability)
            == permission_grants_capability(name, capability)
}

}

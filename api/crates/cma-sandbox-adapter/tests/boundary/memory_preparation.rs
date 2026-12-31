use cma_runtime_wire::WorkspaceSource;
use cma_sandbox_adapter::memory_preparation::{
    prepared_agent_without_credential, prepared_workspace_without_credential,
};

#[test]
fn prepared_agent_requires_installed_preparation() {
    for (ready, receipt, expected) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (true, true, true),
    ] {
        assert_eq!(prepared_agent_without_credential(ready, receipt), expected);
    }
}

#[test]
fn only_the_exact_default_empty_workspace_may_use_preparation() {
    let init = WorkspaceSource::Init;
    let clone = WorkspaceSource::Clone {
        url: "https://example.invalid/fixture".into(),
        reference: None,
    };
    for (name, source, connected, commands, ready, receipt, expected) in [
        ("workspace", &init, false, false, true, true, true),
        ("Workspace", &init, false, false, true, true, false),
        ("workspace-extra", &init, false, false, true, true, false),
        ("workspace", &clone, false, false, true, true, false),
        ("workspace", &init, true, false, true, true, false),
        ("workspace", &init, false, true, true, true, false),
        ("workspace", &init, false, false, false, true, false),
        ("workspace", &init, false, false, true, false, false),
    ] {
        assert_eq!(
            prepared_workspace_without_credential(name, source, connected, commands, ready, receipt),
            expected
        );
    }
}

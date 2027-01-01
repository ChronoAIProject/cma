use cma_sandbox_domain::execution::ProvisioningExecution;
use cma_sandbox_domain::inline_workspace::{CreateInlineWorkspace, InlineWorkspaceSource};
use cma_sandbox_domain::SandboxModelError;
use serde_json::{from_value, json, to_value};

#[test]
fn provisioning_execution_limits_and_wire() {
    let default = ProvisioningExecution::default();
    let stored = json!({
        "command_timeout_seconds": 600,
        "total_timeout_seconds": 1800,
        "clone_depth": 50
    });
    assert_eq!(to_value(default).unwrap(), stored);
    assert_eq!(
        from_value::<ProvisioningExecution>(stored).unwrap(),
        default
    );

    let error = SandboxModelError::invalid_value("provisioning.execution");
    for (command_timeout_seconds, total_timeout_seconds, clone_depth, valid) in [
        (1, 1, 1, true),
        (600, 600, 1_000, true),
        (600, 1_800, 1_000, true),
        (0, 1, 1, false),
        (601, 1_800, 50, false),
        (5, 4, 50, false),
        (1, 1_801, 50, false),
        (1, 2, 0, false),
        (1, 2, 1_001, false),
    ] {
        let execution = ProvisioningExecution {
            command_timeout_seconds,
            total_timeout_seconds,
            clone_depth,
        };
        assert_eq!(
            execution.validate(),
            if valid { Ok(()) } else { Err(error.clone()) }
        );
    }
}

#[test]
fn provisioning_execution_successor_retains_every_pinned_field() {
    let current = ProvisioningExecution::default();
    let error = SandboxModelError::invalid_value("provisioning.execution");
    assert_eq!(
        ProvisioningExecution::validate_successor(None, None),
        Ok(())
    );
    assert_eq!(
        ProvisioningExecution::validate_successor(None, Some(current)),
        Ok(())
    );
    assert_eq!(
        ProvisioningExecution::validate_successor(Some(current), Some(current)),
        Ok(())
    );
    assert_eq!(
        ProvisioningExecution::validate_successor(Some(current), None),
        Err(error.clone())
    );
    for changed in [
        ProvisioningExecution {
            command_timeout_seconds: 599,
            ..current
        },
        ProvisioningExecution {
            total_timeout_seconds: 1_799,
            ..current
        },
        ProvisioningExecution {
            clone_depth: 49,
            ..current
        },
    ] {
        assert_eq!(changed.validate(), Ok(()));
        assert_eq!(
            ProvisioningExecution::validate_successor(Some(current), Some(changed)),
            Err(error.clone())
        );
    }
    let invalid = ProvisioningExecution {
        clone_depth: 0,
        ..current
    };
    assert_eq!(
        ProvisioningExecution::validate_successor(None, Some(invalid)),
        Err(error.clone())
    );
    assert_eq!(
        ProvisioningExecution::validate_successor(Some(invalid), Some(invalid)),
        Err(error)
    );
}

#[test]
fn inline_workspace_request_retains_both_wire_shapes() {
    let empty_wire = json!({"source": {"type": "empty"}});
    let empty = CreateInlineWorkspace {
        source: InlineWorkspaceSource::Empty,
        name: None,
    };
    assert_eq!(
        from_value::<CreateInlineWorkspace>(empty_wire.clone()).unwrap(),
        empty
    );
    assert_eq!(to_value(empty).unwrap(), empty_wire);

    let repository_wire = json!({
        "source": {
            "type": "git_repository",
            "url": "https://example.com/example/repository",
            "reference": "main"
        },
        "name": "work"
    });
    let repository = CreateInlineWorkspace {
        source: InlineWorkspaceSource::GitRepository {
            url: "https://example.com/example/repository".to_owned(),
            reference: Some("main".to_owned()),
        },
        name: Some("work".to_owned()),
    };
    assert_eq!(
        from_value::<CreateInlineWorkspace>(repository_wire.clone()).unwrap(),
        repository
    );
    assert_eq!(to_value(repository).unwrap(), repository_wire);

    let implicit_ref = json!({
        "source": {"type": "git_repository", "url": "https://example.com/example/repository"}
    });
    let decoded = from_value::<CreateInlineWorkspace>(implicit_ref.clone()).unwrap();
    assert_eq!(to_value(decoded).unwrap(), implicit_ref);
    assert!(from_value::<CreateInlineWorkspace>(json!({
        "source": {"type": "git_repository", "url": "https://example.com/example/repository", "extra": true}
    })).is_err());
}

//! Which process a Sandbox accepts as its own, and when its first boot is recorded.
use cma_runtime_wire::runtime_status::RuntimeStatus;
use cma_sandbox_domain::sandbox::runtime_health::rules::{
    boot_binding_matches, boot_record, observed_process, BootObservation, BootRecord,
    ObservedProcess,
};
use cma_sandbox_domain::sandbox::Sandbox;

mod sandbox_support;
use sandbox_support::{sandbox, Provider, UPDATED};

const LATER: &str = "2026-01-02T03:04:06Z";
const EARLIER: &str = "2026-01-02T03:04:04Z";

fn report(sandbox: &Sandbox<Provider>, boot: char) -> RuntimeStatus {
    let home = sandbox.lifecycle.home.as_ref().unwrap();
    RuntimeStatus {
        sandbox_id: sandbox.id.to_string(),
        generation: 1,
        home_identity: home.attachment().unwrap().identity().unwrap(),
        boot_id: boot.to_string().repeat(32),
        installation_ready: true,
        credential_ready: true,
        restore_pending: false,
        agent_processes: 1,
        agent_browser: false,
        agent_filesystem: false,
        agent_attachment_upload: false,
        agent_skill_install: false,
        agent_skill_upgrade: false,
        agent_model_catalog: false,
        exact_github_credential_route: false,
        github_repository_scope: false,
        owner_watermark: None,
    }
}

#[test]
fn only_the_own_runtime_reports_a_process() {
    let known = ObservedProcess {
        credential_delivered: true,
        credential_ready: true,
        agent_processes: 1,
        identity_matches: Some(true),
        recorded_boot: Some("boot-a"),
        observed_boot: "boot-a",
    };
    assert_eq!(observed_process(known), Some(true));
    for delivered in [false, true] {
        for ready in [false, true] {
            for agent_processes in [0, 1, u16::MAX] {
                for identity_matches in [None, Some(false), Some(true)] {
                    for (recorded_boot, same) in [
                        (None, true),
                        (Some("boot-a"), true),
                        (Some("boot-b"), false),
                    ] {
                        let refused = (delivered && !ready && agent_processes != 0)
                            || identity_matches != Some(true);
                        assert_eq!(
                            observed_process(ObservedProcess {
                                credential_delivered: delivered,
                                credential_ready: ready,
                                agent_processes,
                                identity_matches,
                                recorded_boot,
                                ..known
                            }),
                            (!refused).then_some(same)
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_boot_is_recorded_once_by_its_own_process() {
    let first = BootObservation {
        same_process: Some(true),
        at: Some(10),
        updated_at: Some(10),
        recorded: false,
        revision: 3,
    };
    let written = Some(BootRecord::Write { revision: 4 });
    for (observation, record) in [
        (first, written),
        (
            BootObservation {
                updated_at: None,
                ..first
            },
            written,
        ),
        (
            BootObservation {
                recorded: true,
                revision: u64::MAX,
                ..first
            },
            Some(BootRecord::Keep),
        ),
        (
            BootObservation {
                at: Some(9),
                ..first
            },
            None,
        ),
        (BootObservation { at: None, ..first }, None),
        (
            BootObservation {
                same_process: Some(false),
                ..first
            },
            None,
        ),
        (
            BootObservation {
                same_process: None,
                ..first
            },
            None,
        ),
        (
            BootObservation {
                revision: u64::MAX,
                ..first
            },
            None,
        ),
        (
            BootObservation {
                revision: u64::MAX - 1,
                ..first
            },
            Some(BootRecord::Write { revision: u64::MAX }),
        ),
    ] {
        assert_eq!(boot_record(observation), record, "{observation:?}");
    }
}

#[test]
fn the_first_boot_is_stored_and_a_replacement_is_not() {
    let mut sandbox = sandbox();
    let original = sandbox.clone();
    let binding = original.runtime.clone().unwrap();
    let status = report(&sandbox, 'a');
    assert_eq!(sandbox.runtime_process_matches(&status), Ok(true));
    for at in [EARLIER, "soon"] {
        assert!(sandbox
            .record_runtime_boot(&binding, &status, at.into())
            .is_err());
        assert_eq!(sandbox, original);
    }
    sandbox
        .record_runtime_boot(&binding, &status, LATER.into())
        .unwrap();
    let mut expected = original.clone();
    expected.runtime.as_mut().unwrap().boot_id = Some(status.boot_id.clone());
    expected.revision += 1;
    expected.updated_at = LATER.into();
    assert_eq!(sandbox, expected);

    // The caller still holds the old binding, then the new one.
    assert!(sandbox
        .record_runtime_boot(&binding, &status, LATER.into())
        .is_err());
    let binding = sandbox.runtime.clone().unwrap();
    assert_eq!(
        sandbox.record_runtime_boot(&binding, &status, LATER.into()),
        Ok(())
    );
    let replacement = report(&sandbox, 'b');
    assert_eq!(sandbox.runtime_process_matches(&replacement), Ok(false));
    assert!(sandbox
        .record_runtime_boot(&binding, &replacement, LATER.into())
        .is_err());
    assert_eq!(sandbox, expected);
}

#[test]
fn an_unknown_home_or_runtime_refuses_every_report() {
    let sandbox = sandbox();
    let status = report(&sandbox, 'a');
    let mut without_home = sandbox.clone();
    without_home.lifecycle.home = None;
    let mut unbound = sandbox.clone();
    unbound.lifecycle.home.as_mut().unwrap().receipt = None;
    let mut unnamed = sandbox.clone();
    let receipt = &mut unnamed.lifecycle.home.as_mut().unwrap().receipt;
    receipt.as_mut().unwrap().storage_generation.clear();
    let mut without_generation = sandbox.clone();
    let runtime = without_generation.runtime.as_mut().unwrap();
    runtime.provision_generation = None;
    for changed in [without_home, unbound, unnamed, without_generation] {
        assert_eq!(changed.updated_at, UPDATED);
        assert!(changed.runtime_process_matches(&status).is_err());
    }
    for foreign in [
        RuntimeStatus {
            sandbox_id: "sandbox-b".into(),
            ..status.clone()
        },
        RuntimeStatus {
            generation: 2,
            ..status.clone()
        },
        RuntimeStatus {
            home_identity: "h".repeat(43),
            ..status.clone()
        },
        RuntimeStatus {
            credential_ready: false,
            ..status.clone()
        },
    ] {
        assert!(sandbox.runtime_process_matches(&foreign).is_err());
    }
}

#[test]
fn boot_requires_the_exact_retained_binding_before_report_validation() {
    use cma_sandbox_domain::SandboxModelError;

    let mut value = sandbox();
    let observed = report(&value, 'a');
    let retained = value.runtime.clone().unwrap();
    let mut stale = retained.clone();
    stale.bound_at = UPDATED.into();

    assert!(boot_binding_matches(Some(&retained), &retained));
    assert!(!boot_binding_matches(Some(&retained), &stale));
    assert!(!boot_binding_matches(None, &retained));

    let refused = Err(SandboxModelError::InvalidValue {
        field: "sandbox.runtime_process",
    });
    let original = value.clone();
    assert_eq!(
        value.record_runtime_boot(&stale, &observed, LATER.into()),
        refused
    );
    assert_eq!(value, original);

    // A matched binding reaches Sandbox validation. A stale or missing binding must not.
    value.lifecycle.next_authority = 0;
    let invalid = value.clone();
    assert_eq!(
        value.record_runtime_boot(&stale, &observed, LATER.into()),
        refused
    );
    assert_eq!(
        value.record_runtime_boot(&retained, &observed, LATER.into()),
        Err(SandboxModelError::InvalidValue {
            field: "sandbox.lifecycle"
        }),
    );
    assert_eq!(value, invalid);

    value.runtime = None;
    let missing = value.clone();
    assert_eq!(
        value.record_runtime_boot(&retained, &observed, LATER.into()),
        refused
    );
    assert_eq!(value, missing);
}

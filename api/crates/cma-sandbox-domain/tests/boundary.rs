use cma_sandbox_domain::status::{
    sandbox_status_form, stored_sandbox_status, AgentStatus, SandboxStatus, WorkspaceStatus,
    WorktreeStatus, TERMINAL_STATUS_NAMES,
};
use cma_sandbox_domain::{SandboxCredentialPrerequisiteError, SandboxModelError};
use serde_json::{from_value, json, to_value};

fn clone_value<T: Clone>(value: &T) -> T {
    value.clone()
}

fn copy_value<T: Copy>(value: T) -> (T, T) {
    (value, value)
}

fn require_eq<T: Eq>(_: &T) {}

// Each row pins the stored tag, the original enum index, and all legal
// successors. Every omitted edge is checked with the exact typed refusal.
macro_rules! status_matrix {
    (
        $name:ident, $status:ident, $resource:literal;
        $( $variant:ident, $tag:literal, $index:literal => [$($next:ident),*] ),+ $(,)?
    ) => {
        #[test]
        fn $name() {
            use $status::*;
            type Row = ($status, &'static str, &'static str, u32, &'static [$status]);
            let rows: &[Row] =
                &[$(($variant, stringify!($variant), $tag, $index, &[$($next),*])),+];
            for &(from, variant, tag, index, successors) in rows {
                require_eq(&from);
                assert_eq!(clone_value(&from), from);
                assert_eq!(copy_value(from), (from, from));
                assert_eq!(format!("{from:?}"), variant);
                assert_eq!(from.name(), tag);
                assert_eq!(to_value(from).unwrap(), json!(tag));
                assert_eq!(from_value::<$status>(json!(tag)).unwrap(), from);
                assert_eq!(
                    <$status as serde::Deserialize>::deserialize(
                        serde::de::value::U32Deserializer::<serde::de::value::Error>::new(index)
                    ).unwrap(),
                    from
                );
                assert!(from_value::<$status>(json!(tag.to_ascii_uppercase())).is_err());
                assert!(from_value::<$status>(json!(format!(" {tag} "))).is_err());
                for &(to, _, next_tag, next_index, _) in rows {
                    assert_eq!(from == to, index == next_index);
                    let expected = if successors.contains(&to) {
                        Ok(to)
                    } else {
                        Err(SandboxModelError::InvalidTransition {
                            resource: $resource,
                            from: tag,
                            to: next_tag,
                        })
                    };
                    assert_eq!(from.transition(to), expected, "{from:?} -> {to:?}");
                    if let Err(error) = expected {
                        assert_eq!(
                            error.to_string(),
                            format!("invalid {} transition from {tag} to {next_tag}", $resource)
                        );
                    }
                }
            }
            assert!(<$status as serde::Deserialize>::deserialize(
                serde::de::value::U32Deserializer::<serde::de::value::Error>::new(rows.len() as u32)
            ).is_err());
        }
    };
}

status_matrix!(sandbox_transitions, SandboxStatus, "sandbox";
    Provisioning, "provisioning", 0 => [Active, Reviving, Failed, Retiring],
    Active, "active", 1 => [Pausing, Reviving, Rotating, Failed, Retiring],
    Pausing, "pausing", 2 => [Paused, Active, Reviving, Failed, Retiring],
    Paused, "paused", 3 => [Reviving, Failed, Retiring],
    Reviving, "reviving", 4 => [Active, Pausing, Paused, Failed, Retiring],
    Rotating, "rotating", 5 => [Active, Pausing, Paused, Failed, Retiring],
    Retiring, "retiring", 6 => [Retired, Failed],
    Failed, "failed", 7 => [Retiring],
    Retired, "retired", 8 => [],
);

status_matrix!(workspace_transitions, WorkspaceStatus, "workspace";
    Preparing, "preparing", 0 => [Ready, Failed, Removing],
    Ready, "ready", 1 => [Removing],
    Removing, "removing", 2 => [Removed, Failed],
    Failed, "failed", 3 => [Removing],
    Removed, "removed", 4 => [],
);

status_matrix!(worktree_transitions, WorktreeStatus, "worktree";
    Creating, "creating", 0 => [Ready, Failed],
    Ready, "ready", 1 => [Removing],
    Failed, "failed", 2 => [Removing],
    Removing, "removing", 3 => [Removed],
    Removed, "removed", 4 => [],
);

status_matrix!(agent_transitions, AgentStatus, "agent";
    Starting, "starting", 0 => [Ready, Failed, Deleting, Stopping, Stopped],
    Ready, "ready", 1 => [Working, Paused, Stopping, Stopped],
    Working, "working", 2 => [Ready, WaitingApproval, Paused, Stopping, Stopped],
    WaitingApproval, "waiting_approval", 3 => [Working, Ready, Paused, Stopping, Stopped],
    Paused, "paused", 4 => [Ready, Deleting, Stopping, Stopped],
    Stopping, "stopping", 5 => [Stopped, Deleting],
    Stopped, "stopped", 6 => [Restarting, Deleting, Deleted],
    Restarting, "restarting", 7 => [Ready, Stopped, Deleting],
    Deleting, "deleting", 8 => [Deleted],
    Failed, "failed", 9 => [Deleting, Deleted],
    Deleted, "deleted", 10 => [],
);

#[test]
fn sandbox_status_traits() {
    use SandboxStatus::*;
    for (status, tag, work, terminal) in [
        (Provisioning, "provisioning", false, false),
        (Active, "active", true, false),
        (Pausing, "pausing", false, false),
        (Paused, "paused", false, false),
        (Reviving, "reviving", false, false),
        (Rotating, "rotating", false, false),
        (Retiring, "retiring", false, false),
        (Failed, "failed", false, false),
        (Retired, "retired", false, true),
    ] {
        assert_eq!(status.as_str(), tag);
        assert_eq!(status.accepts_work(), work);
        assert_eq!(status.is_terminal(), terminal);
    }
    const ACTIVE_ACCEPTS_WORK: bool = SandboxStatus::Active.accepts_work();
    const RETIRED: &str = SandboxStatus::Retired.name();
    assert_eq!((ACTIVE_ACCEPTS_WORK, RETIRED), (true, "retired"));
}

/// The derived codec that stored the status before.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename = "SandboxStatus", rename_all = "snake_case")]
enum DerivedSandboxStatus {
    Provisioning,
    Active,
    Pausing,
    Paused,
    Reviving,
    Rotating,
    Retiring,
    Failed,
    Retired,
}

#[test]
fn sandbox_status_keeps_every_stored_form() {
    use serde::{
        de::{value, IntoDeserializer},
        Deserialize,
    };
    fn outcome<T: std::fmt::Debug, E: ToString>(read: Result<T, E>) -> Result<String, String> {
        read.map(|status| format!("{status:?}"))
            .map_err(|error| error.to_string())
    }
    let mut accepted = 0;
    let mut same = |new: Result<String, String>, old: Result<String, String>| {
        accepted += usize::from(old.is_ok());
        assert_eq!(new, old);
    };
    let tags = [
        "provisioning",
        "active",
        "pausing",
        "paused",
        "reviving",
        "rotating",
        "retiring",
        "failed",
        "retired",
        "",
        "Active",
        "resuming",
    ];
    for tag in tags {
        for form in [
            json!(tag),
            json!({tag: null}),
            json!({tag: 1}),
            json!({tag: null, "second": null}),
            json!([tag]),
        ] {
            same(
                outcome(from_value::<SandboxStatus>(form.clone())),
                outcome(from_value::<DerivedSandboxStatus>(form.clone())),
            );
            let text = form.to_string();
            same(
                outcome(serde_json::from_str::<SandboxStatus>(&text)),
                outcome(serde_json::from_str::<DerivedSandboxStatus>(&text)),
            );
        }
    }
    for form in [json!(null), json!(0), json!(true), json!({})] {
        same(
            outcome(from_value::<SandboxStatus>(form.clone())),
            outcome(from_value::<DerivedSandboxStatus>(form)),
        );
    }
    for place in 0..12_u32 {
        let read = || IntoDeserializer::<value::Error>::into_deserializer(place);
        same(
            outcome(SandboxStatus::deserialize(read())),
            outcome(DerivedSandboxStatus::deserialize(read())),
        );
    }
    // Nine tags as text and as a key without content, both from a value and from a text, and nine places.
    assert_eq!(accepted, 9 * 4 + 9);
    for place in 0..9 {
        let status = stored_sandbox_status(place).unwrap();
        assert_eq!(sandbox_status_form(status), (place, status.as_str()));
        let old = DerivedSandboxStatus::deserialize(json!(status.as_str())).unwrap();
        assert_eq!(to_value(status).unwrap(), to_value(old).unwrap());
    }
    assert_eq!(stored_sandbox_status(9), None);
}

#[test]
fn agent_status_traits() {
    use AgentStatus::*;
    for (status, tag, live, terminal) in [
        (Starting, "starting", true, false),
        (Ready, "ready", true, false),
        (Working, "working", true, false),
        (WaitingApproval, "waiting_approval", true, false),
        (Paused, "paused", true, false),
        (Stopping, "stopping", false, false),
        (Stopped, "stopped", false, false),
        (Restarting, "restarting", false, false),
        (Deleting, "deleting", false, false),
        (Failed, "failed", false, false),
        (Deleted, "deleted", false, true),
    ] {
        assert_eq!(status.as_str(), tag);
        assert_eq!(status.is_live(), live);
        assert_eq!(status.is_terminal(), terminal);
    }
    const STARTING_LIVE: bool = AgentStatus::Starting.is_live();
    const DELETED_TERMINAL: bool = AgentStatus::Deleted.is_terminal();
    assert_eq!((STARTING_LIVE, DELETED_TERMINAL), (true, true));
}

#[test]
fn workspace_status_traits() {
    use WorkspaceStatus::*;
    for (status, tag, terminal) in [
        (Preparing, "preparing", false),
        (Ready, "ready", false),
        (Removing, "removing", false),
        (Failed, "failed", false),
        (Removed, "removed", true),
    ] {
        assert_eq!(status.as_str(), tag);
        assert_eq!(status.is_terminal(), terminal);
    }
    assert_eq!(TERMINAL_STATUS_NAMES, ["retired", "deleted", "removed"]);
}

#[test]
fn update_refusals() {
    use SandboxStatus::*;
    for (status, reason) in [
        (Provisioning, Some("Runtime updates are unavailable while the Sandbox is provisioning.")),
        (Active, None),
        (Pausing, Some("Runtime updates are unavailable while the Sandbox is pausing.")),
        (Paused, None),
        (Reviving, Some("Runtime updates are unavailable while the Sandbox is resuming.")),
        (Rotating, Some("Runtime updates are unavailable during Sandbox runtime rotation.")),
        (Retiring, Some("The Sandbox is retiring. Runtime updates are unavailable.")),
        (Failed, Some("Runtime updates are blocked by the Sandbox failure. Open Technical details for the reported failure.")),
        (Retired, Some("The Sandbox is retired. Runtime updates are unavailable.")),
    ] {
        assert_eq!(status.runtime_update_blocked_reason(), reason);
    }
}

#[test]
fn validation_errors() {
    const FIELD_ERROR: SandboxModelError = SandboxModelError::invalid_value("some.field");
    assert_eq!(
        FIELD_ERROR,
        SandboxModelError::InvalidValue {
            field: "some.field"
        }
    );
    assert_eq!(FIELD_ERROR.to_string(), "invalid some.field");
    let prerequisite = SandboxModelError::Prerequisite {
        resource: "worktree",
        detail: "workspace is unavailable",
    };
    assert_eq!(
        prerequisite.to_string(),
        "worktree prerequisite is not satisfied: workspace is unavailable"
    );
    assert!(std::error::Error::source(&prerequisite).is_none());
}

#[test]
fn completed_transitions_return_the_requested_status() {
    assert_eq!(
        SandboxStatus::Retiring.transition(SandboxStatus::Retired),
        Ok(SandboxStatus::Retired)
    );
    assert_eq!(
        WorkspaceStatus::Removing.transition(WorkspaceStatus::Removed),
        Ok(WorkspaceStatus::Removed)
    );
    assert_eq!(
        WorktreeStatus::Removing.transition(WorktreeStatus::Removed),
        Ok(WorktreeStatus::Removed)
    );
    assert_eq!(
        AgentStatus::Deleting.transition(AgentStatus::Deleted),
        Ok(AgentStatus::Deleted)
    );
}

mod admission_cases;
#[path = "boundary/home_backup.rs"]
mod home_backup_cases;
mod lease_cases;
mod ownership_cases;
mod pause_cases;
mod placement_cases;

#[test]
fn backup_expiry_uses_an_inclusive_deadline() {
    use cma_sandbox_domain::backup_retention::retention_is_due;

    assert!(!retention_is_due(100, 99));
    assert!(retention_is_due(100, 100));
    assert!(retention_is_due(100, 101));
}

#[test]
fn backup_counter_successor_refuses_past_the_signed_store_bound() {
    use cma_sandbox_domain::home_backup::{increment, HomeBackupError};

    assert_eq!(increment(0), Ok(1));
    assert_eq!(
        increment(9_223_372_036_854_775_806),
        Ok(9_223_372_036_854_775_807)
    );
    assert_eq!(
        increment(9_223_372_036_854_775_807),
        Err(HomeBackupError::Exhausted)
    );
    assert_eq!(increment(u64::MAX), Err(HomeBackupError::Exhausted));
}

#[test]
fn orphan_import_needs_complete_evidence_and_preserves_existing_authority() {
    use cma_sandbox_domain::backup_retention::{
        orphan_disposition, HomeBackupOrphanDecision as Decision, OrphanCatalogStatus as Catalog,
    };

    assert_eq!(
        orphan_disposition(Catalog::Missing, false, false),
        Decision::AwaitEvidence
    );
    assert_eq!(
        orphan_disposition(Catalog::Missing, false, true),
        Decision::ImportByCreationTime
    );
    assert_eq!(
        orphan_disposition(Catalog::Missing, true, false),
        Decision::AdmitDeletion
    );
    assert_eq!(
        orphan_disposition(Catalog::Recorded, false, true),
        Decision::Catalogued
    );
    assert_eq!(
        orphan_disposition(Catalog::Deleting, false, false),
        Decision::AdmitDeletion
    );
}

mod command_ledger_cases;
mod command_readiness_cases;

#[test]
fn unbound_commands_respect_the_binding_namespace() {
    use cma_sandbox_domain::command_parent::unbound_command_authority_allowed;

    assert!(unbound_command_authority_allowed(b"binding", false));
    assert!(unbound_command_authority_allowed(b"Binding:example", false));
    assert!(unbound_command_authority_allowed(b"", false));
    assert!(!unbound_command_authority_allowed(b"binding:", false));
    assert!(!unbound_command_authority_allowed(
        b"binding:example",
        false
    ));
    assert!(!unbound_command_authority_allowed(b"user:example", true));
}

#[test]
fn continuation_requires_the_bound_parent_and_current_actor() {
    use cma_sandbox_domain::command_parent::*;
    use cma_types::{SubjectId, resource_access::ResourceOwner};

    let binding = BindingAdmission {
        provider_conversation: "conversation-a",
        binding_authority: "binding:a",
        generation: 9,
        agent_id: "agt_a",
        subject: "sub_a",
    };
    let command = BindingCommandIdentity {
        provider_conversation: Some("conversation-a"),
        authority_id: "binding:a",
        grant_revision: Some(9),
        policy_revision: 1,
        has_replay_principal: false,
        agent_id: "agt_a",
        api_actor_without_delegation: Some("sub_a"),
        api_source: true,
    };
    let person = ResourceOwner::Person {
        subject: SubjectId("sub_a".into()),
    };
    let organization = ResourceOwner::Organization {
        subject: SubjectId("sub_a".into()),
    };
    let other = ResourceOwner::Person {
        subject: SubjectId("sub_b".into()),
    };
    assert!(binding_command_matches(binding, command, &person, &person));
    assert!(!binding_command_matches(
        binding,
        command,
        &person,
        &organization
    ));
    assert!(!binding_command_matches(binding, command, &person, &other));
    assert!(binding_command_matches(
        binding,
        command,
        &organization,
        &organization
    ));
    assert!(!binding_command_matches(
        binding,
        BindingCommandIdentity {
            grant_revision: Some(8),
            ..command
        },
        &person,
        &person,
    ));
    assert!(!binding_command_matches(
        binding,
        BindingCommandIdentity {
            provider_conversation: Some("conversation-b"),
            ..command
        },
        &person,
        &person,
    ));

    let expected = ExpectedCommandParent {
        command_id: "cmd_original",
        response_id: "resp_original",
        fingerprint: "exact",
        binding_generation: 9,
    };
    let parent = RetainedCommandParent {
        command_id: "cmd_original",
        response_id: Some("resp_original"),
        fingerprint: "exact",
        grant_revision: Some(9),
        authority_id: b"binding:a",
        direct_event: true,
        agent_id: "agt_a",
    };
    let child = ContinuationChild {
        agent_id: "agt_a",
        same_authorization: true,
        same_owner: true,
        same_actor: true,
        api_source: true,
        plain_append: true,
    };
    assert!(continuation_parent_matches(expected, parent, child));
    assert!(!continuation_parent_matches(
        expected,
        parent,
        ContinuationChild {
            same_actor: false,
            ..child
        }
    ));
    assert!(!continuation_parent_matches(
        expected,
        parent,
        ContinuationChild {
            plain_append: false,
            ..child
        }
    ));
    assert!(!continuation_parent_matches(
        expected,
        RetainedCommandParent {
            response_id: Some("resp_other"),
            ..parent
        },
        child
    ));
}

#[test]
fn authorization_audit_fields_and_refusals() {
    use cma_sandbox_domain::access_audit::{InvalidResourceAudit, ResourceAuthorizationAudit};
    let stored = json!({
        "target": {"kind": "sandbox", "sandbox_id": "sandbox"},
        "sandbox_id": "sandbox",
        "sandbox_created_at": "2026-01-01T00:00:00Z",
        "owner": {"kind": "person", "subject": "owner"},
        "actor": {"kind": "human", "subject": "owner"},
        "policy_revision": 0,
        "capability": "view_history",
        "captured_at": "2026-01-01T00:00:01Z",
        "observations": [{
            "capabilities": ["view_history"],
            "basis": {"kind": "personal_owner"}
        }]
    });
    let audit = from_value::<ResourceAuthorizationAudit>(stored.clone()).unwrap();
    assert_eq!(audit.validate(), Ok(()));
    assert_eq!(to_value(audit).unwrap(), stored);
    let granted = stored["observations"][0].clone();
    let unrelated = json!({
        "capabilities": ["manage_sharing"],
        "basis": {"kind": "global_operator"}
    });
    for (count, expected) in [(130, Ok(())), (131, Err(InvalidResourceAudit))] {
        let mut bounded = stored.clone();
        let mut observations = vec![unrelated.clone(); count - 1];
        observations.push(granted.clone());
        bounded["observations"] = json!(observations);
        let audit = from_value::<ResourceAuthorizationAudit>(bounded).unwrap();
        assert_eq!(audit.validate(), expected);
    }
    for (field, value) in [
        ("captured_at", json!("invalid")),
        ("policy_revision", json!(9_223_372_036_854_775_808_u64)),
        ("observations", json!([])),
        ("capability", json!("manage_sharing")),
        (
            "observations",
            json!([granted, {"capabilities": [], "basis": {"kind": "global_operator"}}]),
        ),
    ] {
        let mut invalid = stored.clone();
        invalid[field] = value;
        let audit = from_value::<ResourceAuthorizationAudit>(invalid).unwrap();
        assert_eq!(audit.validate(), Err(InvalidResourceAudit));
    }
}

#[test]
fn authorization_audit_basis_checks_retained_evidence() {
    use cma_sandbox_domain::access_audit::{InvalidResourceAudit, ResourceAuthorizationAudit};
    let uid = "synthetic-owner";
    let records = [
        (
            json!({"kind":"external_binding","binding_id":"binding","generation":9_223_372_036_854_775_807_u64}),
            json!({"kind":"external_binding","binding_id":"binding","generation":0}),
        ),
        (
            json!({"kind":"share_recipient","subject":uid,"share":{
                "id":"share","revision":11,"mode":"view","selector":{"kind":"sandbox","sandbox_id":"sandbox"}
            }}),
            json!({"kind":"share_recipient","subject":uid,"share":{
                "id":"share","revision":12,"mode":"view","selector":{"kind":"sandbox","sandbox_id":"sandbox"}
            }}),
        ),
        (
            json!({"kind":"organization","issuer":"issuer","organization":"org","role":"member",
                "observed_at":"2026-01-01T00:00:00Z","expires_at":"2026-01-01T00:01:00Z","share":null}),
            json!({"kind":"organization","issuer":"issuer","organization":"org","role":"member",
                "observed_at":"2026-01-01T00:00:00Z","expires_at":"2026-01-01T00:01:01Z","share":null}),
        ),
    ];
    for (accepted, refused) in records {
        for (basis, expected) in [(accepted, Ok(())), (refused, Err(InvalidResourceAudit))] {
            let audit = from_value::<ResourceAuthorizationAudit>(json!({
                "target":{"kind":"sandbox","sandbox_id":"sandbox"},
                "sandbox_id":"sandbox",
                "sandbox_created_at":"2026-01-01T00:00:00Z",
                "owner":{"kind":"person","subject":uid},
                "actor":{"kind":"human","subject":uid},
                "policy_revision":11,
                "capability":"view_history",
                "captured_at":"2026-01-01T00:01:01Z",
                "observations":[{"capabilities":["view_history"],"basis":basis}]
            }))
            .unwrap();
            assert_eq!(audit.validate(), expected);
        }
    }
}

mod access_services_cases;

#[test]
fn sandbox_credential_prerequisite_codes() {
    use SandboxCredentialPrerequisiteError::*;
    let services = vec![cma_types::ServiceId::new("api-example")];
    for (error, expected) in [
        (SetupRequired, "sandbox_credential_setup_required"),
        (ConnectionsRequired { services }, "connections_required"),
        (Unavailable("fixture".into()), "connection_unavailable"),
    ] {
        assert_eq!(error.code(), expected);
    }
}

mod store_cases;
mod work_retry_cases;

use cma_sandbox_domain::quota::SandboxQuotaOverride;
use cma_sandbox_domain::quota_usage::SandboxQuotaUsage;

#[test]
fn owner_override_precedes_default_and_is_capped() {
    let inherited = SandboxQuotaOverride {
        revision: 2,
        limit: None,
    };
    let override_cap = SandboxQuotaOverride {
        revision: 2,
        limit: Some(30),
    };
    let stopped = SandboxQuotaOverride {
        revision: 2,
        limit: Some(0),
    };
    assert_eq!(inherited.effective_limit(10, None), 10);
    assert_eq!(inherited.effective_limit(10, Some(4)), 4);
    assert_eq!(override_cap.effective_limit(10, None), 30);
    assert_eq!(override_cap.effective_limit(10, Some(20)), 20);
    assert_eq!(override_cap.effective_limit(10, Some(40)), 30);
    assert_eq!(override_cap.effective_limit(10, Some(0)), 0);
    assert_eq!(stopped.effective_limit(10, None), 0);
}

#[test]
fn quota_usage_retains_the_three_stored_counters() {
    let usage = SandboxQuotaUsage {
        active: 7,
        retiring_charged: 3,
        retiring_released: 2,
    };
    let wire = json!({"active": 7, "retiring_charged": 3, "retiring_released": 2});
    assert_eq!(to_value(usage).unwrap(), wire);
    assert_eq!(from_value::<SandboxQuotaUsage>(wire).unwrap(), usage);
}

#[test]
fn authorization_audit_projects_actual_capability_and_identity() {
    use cma_sandbox_domain::access_audit::{InvalidResourceAudit, ResourceAuthorizationAudit};

    let share = json!({
        "id": " share ",
        "revision": 11,
        "mode": "view",
        "selector": {"kind": "sandbox", "sandbox_id": "sandbox"}
    });
    let retained = json!({
        "target": {"kind": "sandbox", "sandbox_id": "sandbox"},
        "sandbox_id": "sandbox",
        "sandbox_created_at": "2026-01-01T00:00:00Z",
        "owner": {"kind": "person", "subject": "owner"},
        "actor": {"kind": "human", "subject": "owner"},
        "policy_revision": 11,
        "capability": "view_history",
        "captured_at": "2026-01-01T00:01:00Z",
        "observations": [{
            "capabilities": ["manage_sharing", "view_history", "manage_sharing"],
            "basis": {
                "kind": "organization",
                "issuer": " issuer ",
                "organization": " org ",
                "role": "member",
                "observed_at": "2026-01-01T00:00:00Z",
                "expires_at": "2026-01-01T00:01:00Z",
                "share": share
            }
        }]
    });
    let validate = |row| {
        from_value::<ResourceAuthorizationAudit>(row)
            .unwrap()
            .validate()
    };
    assert_eq!(validate(retained.clone()), Ok(()));
    let mut wrong_capability = retained.clone();
    wrong_capability["observations"][0]["capabilities"] = json!(["view_details", "manage_sharing"]);
    assert_eq!(validate(wrong_capability), Err(InvalidResourceAudit));

    let unicode_blank = json!("\t\u{2003}\u{00a0}\n");
    for (path, wrong) in [
        (&["issuer"][..], unicode_blank.clone()),
        (&["organization"][..], unicode_blank.clone()),
        (&["share", "id"][..], unicode_blank.clone()),
        (&["share", "revision"][..], json!(12)),
        (&["observed_at"][..], json!("invalid")),
        (&["expires_at"][..], json!("2025-12-31T23:59:59Z")),
    ] {
        let mut invalid = retained.clone();
        let mut field = &mut invalid["observations"][0]["basis"];
        for name in path {
            field = &mut field[*name];
        }
        *field = wrong;
        assert_eq!(validate(invalid), Err(InvalidResourceAudit), "{path:?}");
    }

    for (mut basis, identity) in [
        (
            json!({"kind": "external_binding", "binding_id": " binding ", "generation": 1}),
            "binding_id",
        ),
        (
            json!({"kind": "share_recipient", "subject": " person ", "share": share}),
            "subject",
        ),
    ] {
        let mut row = retained.clone();
        row["observations"][0]["basis"] = basis.clone();
        assert_eq!(validate(row.clone()), Ok(()));
        basis[identity] = unicode_blank.clone();
        row["observations"][0]["basis"] = basis;
        assert_eq!(validate(row), Err(InvalidResourceAudit), "{identity}");
    }
}

#[path = "boundary_cases/agent_creation_title.rs"]
mod agent_creation_title_cases;
#[path = "boundary_cases/agent_preference_record.rs"]
mod agent_preference_record_cases;
#[path = "boundary_cases/connection_scope.rs"]
mod connection_scope_cases;

#[path = "boundary_cases/provenance_comparison.rs"]
mod provenance_comparison;

#[path = "boundary/outbox_debt.rs"]
mod outbox_debt;
#[test]
fn retirement_key_expiry_boundaries() {
    use cma_sandbox_domain::key_expiry::{
        key_expired_for_retirement, retirement_expiry_ceiling_ms,
    };

    assert_eq!(retirement_expiry_ceiling_ms(None, Some(98)), None);
    assert_eq!(retirement_expiry_ceiling_ms(Some(99), None), None);
    assert_eq!(retirement_expiry_ceiling_ms(Some(99), Some(99)), None);
    assert_eq!(retirement_expiry_ceiling_ms(Some(98), Some(99)), None);
    assert_eq!(
        retirement_expiry_ceiling_ms(Some(9_223_372_036_854_775), Some(98)),
        None
    );
    assert_eq!(
        retirement_expiry_ceiling_ms(Some(9_223_372_036_854_774), Some(98)),
        Some(9_223_372_036_854_775_000)
    );
    let expiry = retirement_expiry_ceiling_ms(Some(99), Some(98));
    assert_eq!(expiry, Some(100_000));
    assert!(!key_expired_for_retirement(None, 90_000, 4_000_000));
    assert!(!key_expired_for_retirement(expiry, 90_000, 99_999));
    assert!(!key_expired_for_retirement(expiry, 90_000, 3_999_999));
    assert!(!key_expired_for_retirement(expiry, 4_000_001, 4_000_000));
    assert!(key_expired_for_retirement(expiry, 90_000, 4_000_000));
    assert!(key_expired_for_retirement(expiry, 4_000_000, 4_000_000));
    assert!(!key_expired_for_retirement(
        Some(i64::MAX - 1),
        90_000,
        i64::MAX
    ));
}

#[test]
fn retirement_credential_evidence_boundaries() {
    use cma_sandbox_domain::retirement_expiry_evidence::{
        covered_expiry_key, retirement_expiry_evidence_matches, AcceptedExpiryIdentity,
        ExpiryIssuance, ExpiryTarget, RetirementExpiryEvidence, SealedExpiryTarget,
    };

    let issuance = ExpiryIssuance {
        operation: "op",
        digest: "digest",
        generation: 8,
    };
    let key = SealedExpiryTarget {
        target: ExpiryTarget::Key {
            issuer: "issuer",
            id: "key",
        },
        issuance: Some(issuance),
    };
    let mint = SealedExpiryTarget {
        target: ExpiryTarget::Mint {
            issuer: "issuer",
            operation: "op",
            digest: "digest",
        },
        issuance: Some(issuance),
    };
    assert_eq!(covered_expiry_key(&[key]), Some(0));
    assert_eq!(covered_expiry_key(&[key, mint]), Some(0));
    assert_eq!(covered_expiry_key(&[mint, key]), Some(1));
    assert_eq!(covered_expiry_key(&[]), None);
    assert_eq!(covered_expiry_key(&[mint]), None);
    assert_eq!(covered_expiry_key(&[key, key]), None);
    assert_eq!(
        covered_expiry_key(&[SealedExpiryTarget {
            issuance: None,
            ..key
        }]),
        None
    );
    for foreign_mint in [
        SealedExpiryTarget {
            issuance: None,
            ..mint
        },
        SealedExpiryTarget {
            issuance: Some(ExpiryIssuance {
                generation: 9,
                ..issuance
            }),
            ..mint
        },
        SealedExpiryTarget {
            issuance: Some(ExpiryIssuance {
                operation: "other",
                ..issuance
            }),
            ..mint
        },
        SealedExpiryTarget {
            issuance: Some(ExpiryIssuance {
                digest: "other",
                ..issuance
            }),
            ..mint
        },
        SealedExpiryTarget {
            target: ExpiryTarget::Mint {
                issuer: "other",
                operation: "op",
                digest: "digest",
            },
            ..mint
        },
        SealedExpiryTarget {
            target: ExpiryTarget::Mint {
                issuer: "issuer",
                operation: "other",
                digest: "digest",
            },
            ..mint
        },
        SealedExpiryTarget {
            target: ExpiryTarget::Mint {
                issuer: "issuer",
                operation: "op",
                digest: "other",
            },
            ..mint
        },
    ] {
        assert_eq!(covered_expiry_key(&[key, mint, foreign_mint]), None);
    }

    let sealed = AcceptedExpiryIdentity {
        sandbox: "sandbox",
        owner: "owner",
        issuer: "issuer",
        issuance,
    };
    assert!(retirement_expiry_evidence_matches(
        RetirementExpiryEvidence::Accepted {
            sealed,
            is_accepted: true,
            recorded: Some(sealed),
        }
    ));
    assert!(!retirement_expiry_evidence_matches(
        RetirementExpiryEvidence::Accepted {
            sealed,
            is_accepted: false,
            recorded: Some(sealed),
        }
    ));
    let different_issuance = ExpiryIssuance {
        generation: 9,
        ..issuance
    };
    for recorded in [
        None,
        Some(AcceptedExpiryIdentity {
            sandbox: "other",
            ..sealed
        }),
        Some(AcceptedExpiryIdentity {
            owner: "other",
            ..sealed
        }),
        Some(AcceptedExpiryIdentity {
            issuer: "other",
            ..sealed
        }),
        Some(AcceptedExpiryIdentity {
            issuance: different_issuance,
            ..sealed
        }),
        Some(AcceptedExpiryIdentity {
            issuance: ExpiryIssuance {
                operation: "other",
                ..issuance
            },
            ..sealed
        }),
        Some(AcceptedExpiryIdentity {
            issuance: ExpiryIssuance {
                digest: "other",
                ..issuance
            },
            ..sealed
        }),
    ] {
        assert!(!retirement_expiry_evidence_matches(
            RetirementExpiryEvidence::Accepted {
                sealed,
                is_accepted: true,
                recorded
            }
        ));
    }
    for (material, expected) in [
        (Some("created"), true),
        (None, false),
        (Some("other"), false),
    ] {
        assert_eq!(
            retirement_expiry_evidence_matches(RetirementExpiryEvidence::CreatedAt {
                accepted: "created",
                material
            }),
            expected
        );
    }
    for (qualified_generation, material_key, connection, material_connection, expected) in [
        (Some(8), "key", None, None, true),
        (Some(8), "key", None, Some("service"), true),
        (Some(8), "key", Some("service"), Some("service"), true),
        (Some(8), "key", Some("service"), None, false),
        (Some(8), "key", Some("service"), Some("other"), false),
        (Some(9), "key", None, None, false),
        (None, "key", None, None, false),
        (Some(8), "other", None, None, false),
    ] {
        assert_eq!(
            retirement_expiry_evidence_matches(RetirementExpiryEvidence::Material {
                generation: 8,
                qualified_generation,
                key: "key",
                material_key,
                connection,
                material_connection,
            }),
            expected
        );
    }
    for (receipt_key, receipt_issuance, bound_ms, expected) in [
        (key.target, issuance, 1, true),
        (key.target, issuance, 0, false),
        (key.target, issuance, -1, false),
        (key.target, different_issuance, 1, false),
        (
            ExpiryTarget::Key {
                issuer: "issuer",
                id: "other",
            },
            issuance,
            1,
            false,
        ),
        (
            ExpiryTarget::Key {
                issuer: "other",
                id: "key",
            },
            issuance,
            1,
            false,
        ),
        (mint.target, issuance, 1, false),
    ] {
        assert_eq!(
            retirement_expiry_evidence_matches(RetirementExpiryEvidence::Receipt {
                key: key.target,
                issuance,
                receipt_key,
                receipt_issuance,
                bound_ms,
            }),
            expected
        );
    }
}

mod open_send;

mod agent_transition_cases;

mod home_recovery_cases;

mod mutation_guard_cases;

mod profile_roster_cases;

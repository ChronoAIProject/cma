use super::command_test_support::workspace;
use super::lifecycle::{ActiveOpLease, MajorOpKind};
use super::lifecycle_test_support::{sandbox, NOW};
use super::lifecycle_tests::lease;
use super::runtime_update_test_support::native;
use super::store::{sandbox_content_matches, workspace_content_matches};
use super::*;
use crate::released_runtime::ReleasedLane;

const EARLIER: &str = "2030-01-01T00:00:03Z";
const RECORDED: &str = "2030-01-01T00:00:04Z";
const RENEWED: &str = "2030-01-01T00:00:05Z";

fn held(kind: MajorOpKind) -> ActiveOpLease {
    lease(None, "stored-selection", kind, NOW)
}

#[test]
fn an_operation_is_in_flight_only_while_its_status_holds_it() {
    let mut value = sandbox();
    value.hydrate_operation_lease(None);
    value.status = SandboxStatus::Pausing;
    assert_eq!(value.in_flight_operation(), None);

    let pause = held(MajorOpKind::PauseSandbox);
    value.hydrate_operation_lease(Some(pause.clone()));
    assert_eq!(value.in_flight_operation(), Some(&pause));
    for status in [
        SandboxStatus::Active,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Retired,
    ] {
        value.status = status;
        assert_eq!(value.in_flight_operation(), None, "{status:?}");
        assert_eq!(value.operation_lease(), Some(&pause));
    }
}

#[test]
fn the_current_runtime_comes_before_the_suspended_one() {
    let mut value = native();
    let current = value.runtime.clone().unwrap();
    let mut suspended = current.clone();
    suspended.runtime_version = "suspended".into();
    value.lifecycle.suspended_runtime = Some(Box::new(suspended.clone()));
    assert_eq!(value.retained_runtime_binding(), Some(&current));
    value.runtime = None;
    assert_eq!(value.retained_runtime_binding(), Some(&suspended));
    value.lifecycle.suspended_runtime = None;
    assert_eq!(value.retained_runtime_binding(), None);
}

#[test]
fn only_an_open_update_in_progress_names_its_target() {
    let mut value = native();
    let target = "image-v2";
    assert_eq!(value.admitted_runtime_update_target(), None);
    assert!(value
        .request_runtime_update(target.into(), false, NOW.into())
        .unwrap());
    assert_eq!(value.admitted_runtime_update_target(), None);
    let update = lease(
        value.operation_lease(),
        "stored-selection",
        MajorOpKind::UpdateSandboxImage,
        NOW,
    );
    value
        .begin_image_rotation(target.into(), NOW.into(), update)
        .unwrap();
    assert_eq!(value.admitted_runtime_update_target(), Some(target));

    type Change = fn(&mut Sandbox);
    fn request(value: &mut Sandbox) -> &mut SandboxRuntimeUpdateRequest {
        let update = value.lifecycle.runtime_update.as_mut().unwrap();
        update.request.as_mut().unwrap()
    }
    let changes: [Change; 5] = [
        |value| request(value).started_at = None,
        |value| request(value).completed_at = Some(NOW.into()),
        |value| request(value).failed_at = Some(NOW.into()),
        |value| value.status = SandboxStatus::Active,
        |value| value.hydrate_operation_lease(Some(held(MajorOpKind::ReviveSandbox))),
    ];
    for (number, change) in changes.into_iter().enumerate() {
        let mut changed = value.clone();
        change(&mut changed);
        assert_eq!(changed.admitted_runtime_update_target(), None, "{number}");
    }
}

#[test]
fn only_a_managed_image_names_a_released_lane() {
    use SandboxRuntimeImageOrigin::{ManagedDesktop, ManagedMachine, UserSelected};
    let image = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
    for (origin, without_image, with_image) in [
        (None, Some(ReleasedLane::Agent), None),
        (Some(UserSelected), None, None),
        (
            Some(ManagedDesktop),
            Some(ReleasedLane::Agent),
            Some(ReleasedLane::Agent),
        ),
        (
            Some(ManagedMachine),
            Some(ReleasedLane::Machine),
            Some(ReleasedLane::Machine),
        ),
    ] {
        let mut value = sandbox();
        value.lifecycle.runtime_image_origin = origin;
        value.profile.content.runtime_image = None;
        assert_eq!(value.managed_runtime_lane(), without_image, "{origin:?}");
        value.profile.content.runtime_image = Some(image.clone());
        assert_eq!(value.managed_runtime_lane(), with_image, "{origin:?}");
    }
}

#[test]
fn a_stored_sandbox_may_differ_only_by_a_renewed_expiry() {
    let leased = |holder: &str, fence, expiry: &str| {
        let mut value = sandbox();
        value.work.lease = Some(SandboxWorkLease {
            holder: holder.into(),
            fence,
            expires_at: expiry.into(),
        });
        value
    };
    let expected = leased("member-a", 7, RECORDED);
    let matches = |stored: &Sandbox| sandbox_content_matches(Some(stored), &expected);
    assert!(matches(&expected));
    assert!(matches(&leased("member-a", 7, RENEWED)));
    assert!(!matches(&leased("member-a", 7, EARLIER)));
    assert!(!matches(&leased("member-b", 7, RENEWED)));
    assert!(!matches(&leased("member-a", 8, RENEWED)));
    assert!(!sandbox_content_matches(None, &expected));
    let mut changed = leased("member-a", 7, RENEWED);
    changed.name.push('x');
    assert!(!matches(&changed));
    let unreadable = leased("member-a", 7, "soon");
    assert!(!sandbox_content_matches(Some(&unreadable), &unreadable));
}

#[test]
fn a_stored_workspace_may_lack_the_numbered_lease() {
    let leased = |fence, expiry: &str| {
        let mut value = workspace("wsp-stored", "sbx-stored", "member");
        value.work.lease = Some(WorkspaceWorkLease {
            holder: "member-a".into(),
            fence,
            expires_at: expiry.into(),
        });
        value
    };
    let numbered = |mut value: Workspace, kind| {
        value.hydrate_operation_lease(Some(held(kind)));
        value
    };
    let plain = leased(7, RECORDED);
    let expected = numbered(plain.clone(), MajorOpKind::PauseSandbox);
    let matches = |stored: &Workspace| workspace_content_matches(Some(stored), &expected);
    assert!(matches(&expected));
    assert!(matches(&plain));
    assert!(matches(&leased(7, RENEWED)));
    assert!(!matches(&leased(7, EARLIER)));
    assert!(!matches(&leased(8, RENEWED)));
    assert!(!matches(&numbered(
        plain.clone(),
        MajorOpKind::ReviveSandbox
    )));
    assert!(!workspace_content_matches(Some(&expected), &plain));
    assert!(!workspace_content_matches(None, &expected));
    let mut changed = leased(7, RENEWED);
    changed.name.push('x');
    assert!(!matches(&changed));
    let unreadable = leased(7, "soon");
    assert!(!workspace_content_matches(Some(&unreadable), &unreadable));
}

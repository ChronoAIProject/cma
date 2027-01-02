//! A record that was read back is the expected one, apart from a later expiry of the same lease.

use super::{sandbox_content_matches, workspace_content_matches};
use crate::sandbox::{
    lifecycle::MajorOpKind,
    runtime_update_lifecycle_tests::successor,
    tests::{sandbox, workspace},
    Sandbox, SandboxWorkLease, Workspace, WorkspaceWorkLease,
};

const EARLIER: &str = "2030-01-01T00:00:03Z";
const EXPIRY: &str = "2030-01-01T00:00:04Z";
const LATER: &str = "2030-01-01T00:00:05Z";

fn leased_sandbox(holder: &str, fence: u64, expiry: &str) -> Sandbox {
    let mut sandbox = sandbox();
    sandbox.work.lease = Some(SandboxWorkLease {
        holder: holder.into(),
        fence,
        expires_at: expiry.into(),
    });
    sandbox
}

fn leased_workspace(holder: &str, fence: u64, expiry: &str) -> Workspace {
    let mut workspace = workspace();
    workspace.work.lease = Some(WorkspaceWorkLease {
        holder: holder.into(),
        fence,
        expires_at: expiry.into(),
    });
    workspace
}

#[test]
fn a_sandbox_may_only_have_a_later_expiry_of_the_same_lease() {
    let expected = leased_sandbox("member-a", 7, EXPIRY);
    let matches = |actual: &Sandbox| sandbox_content_matches(Some(actual), &expected);
    assert!(matches(&expected));
    assert!(matches(&leased_sandbox("member-a", 7, LATER)));
    assert!(!matches(&leased_sandbox("member-a", 7, EARLIER)));
    assert!(!matches(&leased_sandbox("member-b", 7, LATER)));
    assert!(!matches(&leased_sandbox("member-a", 8, LATER)));
    assert!(!matches(&sandbox()), "the stored record has no lease");
    assert!(!sandbox_content_matches(None, &expected));

    let unreadable = leased_sandbox("member-a", 7, "soon");
    assert!(!matches(&unreadable));
    assert!(!sandbox_content_matches(Some(&unreadable), &unreadable));

    let mut changed = leased_sandbox("member-a", 7, LATER);
    changed.owner.0.push('x');
    assert!(!matches(&changed), "a renewal hides no other change");
}

#[test]
fn a_workspace_may_only_have_a_later_expiry_of_the_same_lease() {
    let expected = leased_workspace("member-a", 7, EXPIRY);
    let matches = |actual: &Workspace| workspace_content_matches(Some(actual), &expected);
    assert!(matches(&expected));
    assert!(matches(&leased_workspace("member-a", 7, LATER)));
    assert!(!matches(&leased_workspace("member-a", 7, EARLIER)));
    assert!(!matches(&leased_workspace("member-b", 7, LATER)));
    assert!(!matches(&leased_workspace("member-a", 8, LATER)));
    assert!(!matches(&workspace()), "the stored record has no lease");
    assert!(!workspace_content_matches(None, &expected));

    let unreadable = leased_workspace("member-a", 7, "soon");
    assert!(!matches(&unreadable));
    assert!(!workspace_content_matches(Some(&unreadable), &unreadable));

    let mut changed = leased_workspace("member-a", 7, LATER);
    changed.name.push('x');
    assert!(!matches(&changed), "a renewal hides no other change");
}

#[test]
fn only_a_stored_numbered_lease_is_compared() {
    let plain = leased_workspace("member-a", 7, EXPIRY);
    let mut first = successor(&sandbox(), MajorOpKind::PauseSandbox);
    let mut numbered = plain.clone();
    numbered.hydrate_operation_lease(Some(first.clone()));
    assert!(workspace_content_matches(Some(&plain), &numbered));
    assert!(workspace_content_matches(Some(&numbered), &numbered));
    assert!(!workspace_content_matches(Some(&numbered), &plain));

    first.op_fence += 1;
    let mut other = plain.clone();
    other.hydrate_operation_lease(Some(first));
    assert!(!workspace_content_matches(Some(&numbered), &other));
}

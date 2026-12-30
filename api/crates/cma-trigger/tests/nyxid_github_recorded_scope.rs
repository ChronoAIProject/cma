use cma_trigger::nyxid::github::{
    choices::GitHubInventoryBinding,
    recorded_scope::{
        github_recorded_inventory_scope, GitHubRecordedConnection, GitHubRecordedInventoryScope,
    },
    recorded_scope_rules::{
        github_recorded_scope_assessment, GitHubRecordedScopeEvidence, GitHubRecordedScopeStatus,
    },
    valid_browser_id,
};

fn row<'a>(
    id: &'a str,
    active_oauth: bool,
    scopes: Option<&'a [String]>,
) -> GitHubRecordedConnection<'a> {
    GitHubRecordedConnection {
        id,
        active_oauth,
        scopes,
    }
}

#[test]
fn github_recorded_inventory_distinguishes_missing_unavailable_and_insufficient_scope() {
    use GitHubInventoryBinding::{Exact, Missing, Unverified};
    use GitHubRecordedInventoryScope::{Insufficient, MissingConnection, Satisfied, Unavailable};

    let selected = Exact("selected".into());
    let full = ["repo".into()];
    let public = ["public_repo".into()];
    let invalid = ["repo".into(), "invalid/scope".into()];
    let other = [row("other", true, Some(&full))];
    assert_eq!(
        github_recorded_inventory_scope(&Missing, &other, true),
        MissingConnection
    );
    assert_eq!(
        github_recorded_inventory_scope(&Unverified, &other, true),
        Unavailable
    );
    assert_eq!(
        github_recorded_inventory_scope(&selected, &other, true),
        Unavailable
    );

    let cases = [
        (false, Some(full.as_slice()), true, Unavailable),
        (true, None, true, Unavailable),
        (true, Some(invalid.as_slice()), true, Unavailable),
        (true, Some(&[][..]), true, Insufficient(1)),
        (true, Some(public.as_slice()), false, Insufficient(1)),
        (true, Some(public.as_slice()), true, Satisfied(1)),
        (true, Some(full.as_slice()), false, Satisfied(1)),
    ];
    for (active, scopes, public_write, expected) in cases {
        let rows = [
            row("other", true, Some(&full)),
            row("selected", active, scopes),
            row("selected", true, Some(&full)),
        ];
        assert_eq!(
            github_recorded_inventory_scope(&selected, &rows, public_write),
            expected
        );
    }
}

#[test]
fn github_recorded_assessment_accepts_only_evidence_for_the_requested_id() {
    use GitHubRecordedScopeStatus::{Insufficient, Satisfied, Unavailable};

    let assess =
        |id, evidence| github_recorded_scope_assessment(id, valid_browser_id(id), evidence);
    assert_eq!(
        assess("bad/id", GitHubRecordedScopeEvidence::Satisfied("bad/id")),
        None
    );
    for (evidence, expected) in [
        (GitHubRecordedScopeEvidence::Satisfied("other"), Unavailable),
        (
            GitHubRecordedScopeEvidence::Insufficient("other"),
            Unavailable,
        ),
        (GitHubRecordedScopeEvidence::Unavailable, Unavailable),
        (
            GitHubRecordedScopeEvidence::Satisfied("selected"),
            Satisfied,
        ),
        (
            GitHubRecordedScopeEvidence::Insufficient("selected"),
            Insufficient,
        ),
    ] {
        assert_eq!(assess("selected", evidence), Some(expected));
    }
}

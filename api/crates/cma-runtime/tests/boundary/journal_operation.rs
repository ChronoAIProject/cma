use cma_runtime::filesystem_rules::PathPart::{Normal, Parent};
use cma_runtime::journal_operation::*;

#[test]
fn journal_operation_names_keep_coordinate_and_action() {
    assert_eq!(
        journal_worktree_operation_id("w", "n", JournalWorktreeAction::Add),
        "worktree:w:n:add:v1"
    );
    assert_eq!(
        journal_worktree_operation_id("w", "n", JournalWorktreeAction::Remove),
        "worktree:w:n:remove:v1"
    );
    assert_eq!(
        journal_home_operation_id("slot", JournalHomeAction::Create),
        "agent:slot:home:create:v1"
    );
    assert_eq!(
        journal_home_operation_id("slot", JournalHomeAction::Remove),
        "agent:slot:home:remove:v1"
    );
}

#[test]
fn journal_selector_refuses_unicode_whitespace_and_option_syntax() {
    assert!(journal_worktree_selector("branch/α"));
    for value in ["", "-main", "main\u{a0}other", "main\u{7f}", "main\u{0}"] {
        assert!(!journal_worktree_selector(value), "{value:?}");
    }
}

#[test]
fn journal_working_directory_needs_two_safe_components() {
    assert!(journal_worktree_cwd(Some(&[
        Normal(b"w"),
        Normal(b".worktrees"),
        Normal(b"n")
    ])));
    assert!(!journal_worktree_cwd(Some(&[
        Normal(b"w"),
        Normal(b".worktrees"),
        Normal(b".hidden")
    ])));
    assert!(!journal_worktree_cwd(Some(&[
        Normal(b"w"),
        Parent,
        Normal(b"n")
    ])));
    assert!(!journal_worktree_cwd(None));
}

#[test]
fn journal_operation_binds_the_original_tagged_subject() {
    let addition = OperationEvidence::AddWorktree {
        workspace: "w",
        name: "n",
        base: "HEAD",
        digest_valid: true,
    };
    assert!(journal_operation_subject(
        "worktree:w:n:add:v1",
        b"same",
        b"same",
        addition
    ));
    assert!(!journal_operation_subject(
        "worktree:n:w:add:v1",
        b"same",
        b"same",
        addition
    ));
    assert!(!journal_operation_subject(
        "worktree:w:n:remove:v1",
        b"same",
        b"same",
        addition
    ));
    assert!(!journal_operation_subject(
        "worktree:w:n:add:v1",
        b"same",
        b"other",
        addition
    ));

    let cwd = [Normal(b"w"), Normal(b".worktrees"), Normal(b"n")];
    let home = [
        Normal(b".cma"),
        Normal(b"agents"),
        Normal(b"a"),
        Normal(b"home"),
    ];
    let open = OperationEvidence::OpenAgent {
        agent: "a",
        cwd: Some(&cwd),
        home: Some(&home),
    };
    assert!(journal_operation_subject(
        "agent:a:open:v1",
        b"request",
        b"payload",
        open
    ));
    assert!(journal_operation_subject(
        "agent:a:open:2:v1",
        b"request",
        b"payload",
        open
    ));
    assert!(!journal_operation_subject(
        "agent:a:close:v1",
        b"request",
        b"payload",
        open
    ));
    assert!(!journal_operation_subject(
        "agent:b:open:v1",
        b"request",
        b"payload",
        open
    ));
}

#[test]
fn skill_policy_uses_actual_upgrade_fields() {
    use cma_runtime::skill_install_policy::{
        skill_install_refusal, skill_version_allowed, PreviousSkillReceipt, SkillInstallEvidence,
        SkillInstallRefusal, SkillUpgradeEvidence, SkillVersion,
    };

    assert!(skill_version_allowed(None));
    assert!(skill_version_allowed(Some(&[b'a'; 256])));
    assert!(!skill_version_allowed(Some(b"")));
    assert!(!skill_version_allowed(Some(&[b'a'; 257])));

    let archive = [b'a'; 64];
    let prior_archive = [b'b'; 64];
    let receipt = PreviousSkillReceipt {
        agent: b"agent-1",
        skill: b"example",
        archive: &prior_archive,
        digest: &[b'c'; 64],
    };
    let current = SkillVersion {
        id: "example",
        version: Some(b"2"),
        archive: &archive,
    };
    let initial = SkillInstallEvidence {
        operation: "agent:agent-1:skill:example:install:v1",
        digest: b"computed",
        computed_digest: b"computed",
        agent: "agent-1",
        current,
        upgrade: None,
    };
    assert_eq!(skill_install_refusal(initial), None);
    assert_eq!(
        skill_install_refusal(SkillInstallEvidence {
            computed_digest: b"changed",
            ..initial
        }),
        Some(SkillInstallRefusal::ImmutableRequest)
    );
    assert_eq!(
        skill_install_refusal(SkillInstallEvidence {
            agent: "bad/name",
            ..initial
        }),
        Some(SkillInstallRefusal::AgentName)
    );
    let upgrade = SkillUpgradeEvidence {
        sequence: 2,
        previous: SkillVersion {
            id: "example",
            version: Some(b"1"),
            archive: &prior_archive,
        },
        previous_receipt: Some(receipt),
    };
    let next = SkillInstallEvidence {
        operation: "agent:agent-1:skill:example:upgrade:2:v1",
        upgrade: Some(upgrade),
        ..initial
    };
    assert_eq!(skill_install_refusal(next), None);
    let broken = SkillInstallEvidence {
        upgrade: Some(SkillUpgradeEvidence {
            previous_receipt: Some(PreviousSkillReceipt {
                agent: b"another-agent",
                ..receipt
            }),
            ..upgrade
        }),
        ..next
    };
    assert_eq!(
        skill_install_refusal(broken),
        Some(SkillInstallRefusal::PreviousInstallation)
    );
    assert!(journal_operation_subject(
        next.operation,
        next.digest,
        next.digest,
        OperationEvidence::InstallSkill(next),
    ));
    assert!(!journal_operation_subject(
        broken.operation,
        broken.digest,
        broken.digest,
        OperationEvidence::InstallSkill(broken),
    ));
    assert!(!journal_operation_subject(
        "agent:agent-1:skill:other:upgrade:2:v1",
        next.digest,
        next.digest,
        OperationEvidence::InstallSkill(next),
    ));
}

use cma_runtime::filesystem_rules::PathPart::{Normal, Parent};
use cma_runtime::journal_receipt::{
    journal_agent_path, journal_decoded_receipt, journal_worktree_branch, journal_worktree_path,
    DecodedReceipt, ReceiptSubject,
};

#[test]
fn journal_receipt_paths_use_original_custody() {
    let home = [
        Normal(b".cma"),
        Normal(b"agents"),
        Normal(b"a"),
        Normal(b"home"),
    ];
    assert!(journal_agent_path(b"a", Some(&home)));
    assert!(!journal_agent_path(b"b", Some(&home)));
    assert!(!journal_agent_path(b"a", None));

    let worktree = [Normal(b"w"), Normal(b".worktrees"), Normal(b"n")];
    assert!(journal_worktree_path(b"w", b"n", Some(&worktree)));
    assert!(!journal_worktree_path(b"n", b"w", Some(&worktree)));
    let outside = [Normal(b"w"), Parent, Normal(b"n")];
    assert!(!journal_worktree_path(b"w", b"n", Some(&outside)));
}

#[test]
fn journal_receipt_branch_is_derived_from_name() {
    assert_eq!(journal_worktree_branch("feature"), "cma/feature");
    assert_eq!(journal_worktree_branch(""), "cma/");
}

#[test]
fn journal_decoded_receipt_matches_every_original_field() {
    let subject = ReceiptSubject::AddWorktree {
        workspace: "w",
        name: "n",
    };
    let path = [Normal(b"w"), Normal(b".worktrees"), Normal(b"n")];
    let identity = (b"op".as_slice(), b"digest".as_slice(), b"w".as_slice());
    let check = |branch, path, commit| {
        journal_decoded_receipt(
            b"op",
            b"digest",
            subject,
            DecodedReceipt::WorktreeAdd {
                identity,
                name: "n",
                branch,
                path,
                commit,
            },
        )
    };
    assert!(check(
        "cma/n",
        Some(&path),
        "0000000000000000000000000000000000000000"
    ));
    assert!(!check(
        "cma/w",
        Some(&path),
        "0000000000000000000000000000000000000000"
    ));
    assert!(!check(
        "cma/n",
        None,
        "0000000000000000000000000000000000000000"
    ));
    assert!(!check(
        "cma/n",
        Some(&path),
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    ));

    let subject = ReceiptSubject::OpenAgent {
        agent: "a",
        cwd: "cwd",
        home: "home",
    };
    let check = |cwd, home, conversation| {
        journal_decoded_receipt(
            b"op",
            b"digest",
            subject,
            DecodedReceipt::AgentOpen {
                identity: (b"op", b"digest", b"a"),
                cwd,
                home,
                conversation,
            },
        )
    };
    assert!(check("cwd", "home", None));
    assert!(!check("other", "home", None));
    assert!(!check("cwd", "other", None));
    assert!(!check("cwd", "home", Some(b"")));
}

#[test]
fn journal_skill_receipt_must_match_the_outer_and_nested_identity() {
    let subject = ReceiptSubject::InstallSkill {
        request: (b"operation", b"digest", b"agent"),
        skill: "example",
        archive: "archive",
    };
    let receipt = DecodedReceipt::Skill {
        identity: (b"operation", b"digest", b"agent"),
        skill: "example",
        archive: "archive",
    };
    assert!(journal_decoded_receipt(
        b"operation",
        b"digest",
        subject,
        receipt
    ));
    assert!(!journal_decoded_receipt(
        b"different",
        b"digest",
        subject,
        receipt
    ));
    assert!(!journal_decoded_receipt(
        b"operation",
        b"wrong",
        subject,
        receipt
    ));
}

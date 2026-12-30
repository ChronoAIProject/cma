use cma_runtime::admission::{indeterminate_journal_code, JournalOperation};
use cma_runtime::mutation_subject::mutation_subject_operation;
use cma_runtime::mutation_subject::{same_ordinary_mutation_subject, MutationSubject::*};

#[test]
fn ordinary_mutation_subject_retains_each_field_and_tag() {
    let open = OpenAgent {
        agent: "a",
        cwd: "/repo",
        home: "/home",
    };
    let add = AddWorktree {
        workspace: "ws",
        name: "name",
        base: "base",
    };
    assert!(same_ordinary_mutation_subject(open, open));
    assert!(same_ordinary_mutation_subject(add, add));
    for other in [
        OpenAgent {
            agent: "b",
            cwd: "/repo",
            home: "/home",
        },
        OpenAgent {
            agent: "a",
            cwd: "/else",
            home: "/home",
        },
        OpenAgent {
            agent: "a",
            cwd: "/repo",
            home: "/other-home",
        },
        CloseAgent { agent: "a" },
    ] {
        assert!(!same_ordinary_mutation_subject(open, other));
    }
    assert!(!same_ordinary_mutation_subject(
        add,
        AddWorktree {
            workspace: "ws",
            name: "name",
            base: "other"
        }
    ));
    assert!(!same_ordinary_mutation_subject(
        add,
        RemoveWorktree {
            workspace: "ws",
            name: "name"
        }
    ));
    assert!(!same_ordinary_mutation_subject(
        InstallAgentSkill,
        InstallAgentSkill
    ));
}

#[test]
fn mutation_unknown_outcome_classifies_open_close_and_other() {
    assert_eq!(
        indeterminate_journal_code(mutation_subject_operation(OpenAgent {
            agent: "a",
            cwd: "c",
            home: "h"
        })),
        "agent_open_outcome_unknown"
    );
    assert_eq!(
        indeterminate_journal_code(mutation_subject_operation(CloseAgent { agent: "a" })),
        "agent_close_outcome_unknown"
    );
    for subject in [
        CreateAgentHome { agent: "a" },
        RemoveAgentHome { agent: "a" },
        InstallAgentSkill,
        AddWorktree {
            workspace: "ws",
            name: "name",
            base: "base",
        },
        RemoveWorktree {
            workspace: "ws",
            name: "name",
        },
    ] {
        assert_eq!(
            mutation_subject_operation(subject),
            JournalOperation::RuntimeMutation
        );
    }
}

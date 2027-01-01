use cma_ops::{
    ledger_retirement::agent_observable,
    ledger_retirement_rules::{
        retirement_child_query, retirement_effects, retirement_evidence_start, retirement_output_path,
        retirement_output_size, retirement_sandbox, retirement_sandbox_identity,
        retirement_sandbox_query, retirement_summary, RetirementScope,
    },
};
use mongodb::bson::{doc, Bson};

#[test]
fn retirement_checks_path_size_and_sandbox_before_effects() {
    assert!(retirement_output_path(true, true));
    assert!(!retirement_output_path(false, true));
    assert!(!retirement_output_path(true, false));
    assert!(retirement_output_size(4, 4));
    assert!(!retirement_output_size(5, 4));
    assert!(!retirement_sandbox(""));
    assert!(retirement_sandbox(&"é".repeat(128)));
    assert!(!retirement_sandbox(&"é".repeat(129)));
    assert!(!retirement_sandbox("before\u{85}after"));
    assert!(!retirement_sandbox("before\u{1f}after"));
}

#[test]
fn retirement_rejects_foreign_or_quarantined_rows() {
    assert!(!retirement_sandbox_identity("first", "second"));
    assert!(retirement_sandbox_identity("first", "first"));
    assert!(agent_observable(&doc! {"unrelated": true}, "quarantine"));
    assert!(!agent_observable(
        &doc! {"quarantine": Bson::Null},
        "quarantine"
    ));
}

#[test]
fn retirement_queries_keep_physical_keys_and_one_extra_slot() {
    let sandbox = retirement_sandbox_query("requested");
    assert_eq!(sandbox.collection, "sandboxes");
    assert_eq!(sandbox.key, "_id");
    assert_eq!(sandbox.value, "requested");
    assert_eq!(sandbox.max_seconds, 10);
    let workspaces = retirement_child_query("requested", RetirementScope::Workspaces, 16_384);
    assert_eq!(workspaces.collection, "workspaces");
    assert_eq!(workspaces.sandbox_keys, ["sandbox_id", "record.sandbox_id"]);
    assert_eq!(workspaces.sandbox, "requested");
    assert_eq!(workspaces.sort_key, "_id");
    assert_eq!(workspaces.sort_direction, 1);
    assert_eq!(workspaces.limit, 16_385);
    assert_eq!(workspaces.max_seconds, 10);
    assert!(workspaces.parent.is_none());
    let worktrees = retirement_child_query("requested", RetirementScope::Worktrees(&[]), 0);
    assert_eq!(worktrees.collection, "worktrees");
    assert_eq!(worktrees.limit, 1);
    let parent = worktrees.parent.unwrap();
    assert_eq!(parent.keys, ["workspace_id", "record.workspace_id"]);
    assert!(parent.ids.is_empty());
    let ids = [String::from("first"), String::from("second")];
    let agents = retirement_child_query("requested", RetirementScope::Agents(&ids), u32::MAX);
    assert_eq!(agents.collection, "agents");
    assert_eq!(agents.limit, 4_294_967_296);
    let parent = agents.parent.unwrap();
    assert_eq!(parent.keys, ["worktree_id", "record.worktree_id"]);
    assert_eq!(parent.ids, ids);
}

#[test]
fn retirement_output_is_private_and_summary_cannot_authorize_apply() {
    let plan = retirement_effects();
    assert!(plan.create_new);
    assert_eq!(plan.output_mode, 0o600);
    assert_eq!(plan.observation_timeout_secs, 60);
    assert_eq!(plan.incomplete_length, 0);
    let summary = retirement_summary("result", "evidence", 2, 3, 4, 5);
    assert_eq!(
        summary.format,
        "runtime-ledger-retirement-observation-summary-v1"
    );
    assert_eq!(summary.digest, "result");
    assert_eq!(summary.source_digest, "evidence");
    assert_eq!((summary.agents, summary.worktrees), (2, 3));
    assert_eq!((summary.deleted_agents, summary.removed_worktrees), (4, 5));
    assert!(!summary.apply_authority);
    assert!(!summary.quiescence_verified);
}

#[test]
fn retirement_evidence_starts_with_the_original_digest_and_no_charge() {
    assert_eq!(retirement_evidence_start("fresh"), ("fresh", 0));
}

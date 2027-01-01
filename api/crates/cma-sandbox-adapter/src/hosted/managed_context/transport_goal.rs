//! Project the original runtime goal request and require its complete receipt.

use super::super::managed_context_policy::managed_goal_receipt_matches;

// formal: blocked — Serialize the same Home suffix and session as the retained goal command. | Serde JSON and UTF-8 | A path without the instructions filename cannot start a probe. | managed_context_relocation::goal_checks_require_the_original_home_and_exact_receipt
pub fn goal_input(path: &str, session: &str) -> Option<Vec<u8>> {
    let home = path.strip_suffix("/AGENTS.md")?;
    serde_json::to_vec(&serde_json::json!({
        "home": format!("/home/{home}"), "session": session,
    }))
    .ok()
}

// formal: blocked — Observe every original goal reply field. | Borrowed Serde JSON | Require exactly the version, session and absence fields at the confirmed scope. | managed_context_relocation::goal_checks_require_the_original_home_and_exact_receipt
pub fn goal_receipt_matches(result: &serde_json::Value, session: &str) -> bool {
    managed_goal_receipt_matches(
        result.as_object().map(|fields| fields.len()),
        result.get("version") == Some(&serde_json::Value::from(1)),
        result.get("session").and_then(serde_json::Value::as_str),
        session,
        result.get("goal_absent") == Some(&serde_json::Value::Bool(true)),
    )
}

/// Only the original fixed provider goal probe is carried across the adapter boundary.
pub const GOAL_SCRIPT: &str = include_str!("transport_goal.py");

// formal: blocked — Render the fixed goal script with the original valid Home and session input. | Serde JSON and retained Home suffix | Keep the same input refusal and script arguments. | hosted::managed_context::transport_goal::tests::goal_commands_keep_the_original_pinned_script_and_input
pub fn goal_command(path: &str, session: &str) -> Option<crate::hosted::RuntimeRecoveryCommand> {
    let input = goal_input(path, session)?;
    Some(crate::hosted::RuntimeRecoveryCommand::python_script(GOAL_SCRIPT, input))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosted::managed_context::transport_goal_admission::GoalInput;

    #[test]
    fn goal_commands_keep_the_original_pinned_script_and_input() {
        assert!(goal_command("fixture", "session").is_none());
        let path = "fixture/AGENTS.md";
        let session = "fixture-session";
        let legacy = goal_command(path, session).unwrap();
        use cma_sandbox_contract::ingress_budget::{AllocationPlan, ClassBounds, IngressBudget, IngressClass, IngressOwnershipPolicy, IngressWorkScope};
        let root = IngressBudget::new(1024 * 1024);
        let floor = AllocationPlan::checked("goal fixture floor", &[64 * 1024]).unwrap();
        let policy = IngressOwnershipPolicy::new(root.clone(), ClassBounds::new(root.capacity_bytes(), floor, floor).unwrap()).unwrap();
        let scope = IngressWorkScope::new(policy.admit(IngressClass::Data, floor).unwrap());
        let admitted = GoalInput::new(path, session).unwrap().command_in_scope(&scope).unwrap();
        assert!(admitted.belongs_to(&policy));
        for command in [&legacy, &*admitted] {
            assert_eq!(command.program, "/usr/bin/python3");
            assert_eq!(command.args, ["-I", "-c", GOAL_SCRIPT]);
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&command.input).unwrap(), serde_json::json!({"home": "/home/fixture", "session": session}));
        }
        assert_eq!(legacy.input, goal_input(path, session).unwrap());
        assert_eq!(admitted.input, GoalInput::new(path, session).unwrap().encode().unwrap());
    }
}

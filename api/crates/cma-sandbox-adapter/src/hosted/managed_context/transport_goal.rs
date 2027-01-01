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

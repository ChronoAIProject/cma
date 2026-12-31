//! Select an ACP session identity from its original reply.

use crate::acp_session_validation::{project_session, Refusal};
use serde_json::Value;

// formal: core — Project the JSON string and copy only the checked value. | acp_session_validation::project_session
pub fn read(result: &Value, bounded: bool) -> Result<String, Refusal> {
    let session = result.get("sessionId").and_then(Value::as_str);
    project_session(session, bounded).map(str::to_owned)
}

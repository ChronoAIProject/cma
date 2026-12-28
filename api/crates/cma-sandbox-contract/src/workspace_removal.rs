use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceRemovalOutcome {
    CurrentlyAbsent,
    /// The old canonical operation is complete, but a successor owns the name.
    /// This is a no-effect historical acknowledgement, never an absence proof.
    SuccessorPresent,
}

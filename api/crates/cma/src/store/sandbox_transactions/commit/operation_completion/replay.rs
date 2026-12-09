//! The canonical receipt predicate a terminal write replays against.
use super::SandboxTerminalWrite;
use mongodb::bson::Document;

impl SandboxTerminalWrite {
    /// The exact operation, fence and receipt digest this write settles,
    /// for a caller that classifies a settled terminal with reads alone.
    pub(in crate::store) fn replay(&self) -> &Document {
        &self.replay
    }
}

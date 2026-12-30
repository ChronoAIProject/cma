use super::*;
use cma_usage::usage_export::measured::replay::{read_previous_evidence, PreviousEvidence};

impl CaptureStore {
    pub(super) async fn previous_measured_evidence(
        &self,
        stream: &MeasuredStream,
        minute: u64,
        head: &FactHead,
        session: &mut ClientSession,
    ) -> Result<PreviousEvidence, SandboxStoreError> {
        let row = self
            .collection(EVIDENCE)
            .find_one(doc! {"_id":format!("measured:{}:{}",stream.id,head.evidence_id)})
            .session(session)
            .await
            .map_err(unavailable)?
            .ok_or_else(corrupt)?;
        let bytes = row.get_binary_generic("manifest").map_err(|_| corrupt())?;
        read_previous_evidence(bytes, stream, minute, head).map_err(format_error)
    }
}

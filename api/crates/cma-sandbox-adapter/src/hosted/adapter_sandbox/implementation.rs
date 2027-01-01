use super::super::adapter::Refusal;
use cma_runtime_wire::wire::ResponseFrame;

// formal: blocked — Inspect the exact variant received over Wire. | ResponseFrame | Only the admitted archive digest is a receipt for this upload. | hosted_sandbox_methods::archive_cannot_change_digest
pub fn archive_receipt(expected: &str, response: ResponseFrame) -> Result<(), Refusal> {
    match response {
        ResponseFrame::CacheSkillArchive { sha256 }
            if super::super::adapter_access::archive_echo(expected, &sha256) =>
        {
            Ok(())
        }
        _ => Err(Refusal::Rejected("skill cache receipt changed its digest")),
    }
}

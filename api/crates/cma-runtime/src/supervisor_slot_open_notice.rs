//! Observe the challenge only while the exact fenced Open is in progress.

use super::*;
use cma_runtime_wire::wire::v4::{
    MutationRefusal, OpenAgentSignInNotice, ReadOpenAgentNoticeRequest,
};

impl Supervisor {
    pub(crate) async fn read_open_agent_notice(
        &self,
        request: &ReadOpenAgentNoticeRequest,
        scope: &MutationScope,
    ) -> Fenced<Option<OpenAgentSignInNotice>> {
        let Some(provenance) = request.provenance.as_ref() else {
            return Err(invalid_slot_record());
        };
        let process = self
            .agents
            .read()
            .await
            .get(&request.request.slot)
            .and_then(|process| process.slot.clone());
        let Some(process) = process else {
            return Ok(Ok(None));
        };
        let Some(permit) = process
            .opening
            .get()
            .filter(|permit| {
                permit.matches_open_notice(
                    &request.request.rt_op_id,
                    provenance.originating_fence,
                    scope,
                )
            })
            .cloned()
        else {
            return Ok(Ok(None));
        };
        let accepted_fence = permit.accepted_fence();
        if request.authority_fence < accepted_fence {
            return Ok(Err(MutationRefusal::StaleFence {
                current_fence: accepted_fence,
            }));
        }
        if request.authority_fence > accepted_fence {
            return Ok(Ok(None));
        }
        if process.accepting_attachments() || process.sealed.load(Ordering::Acquire) {
            return Ok(Ok(None));
        }
        self.mutations
            .mutation_ledger()?
            .publish_mutation(&permit, move || {
                if process.accepting_attachments() || process.sealed.load(Ordering::Acquire) {
                    return Ok(None);
                }
                Ok(process.bridge.startup_sign_in_notice())
            })
            .await
    }
}

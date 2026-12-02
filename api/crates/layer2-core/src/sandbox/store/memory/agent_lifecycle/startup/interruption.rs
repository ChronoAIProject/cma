use super::{Agent, MajorOpKind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::sandbox::store) struct MemoryStartupInterruption {
    pub operation_id: String,
    pub kind: MajorOpKind,
    pub fence: u64,
    pub cutoff_seq: u64,
}

impl MemoryStartupInterruption {
    pub(in crate::sandbox::store::memory) fn matches(&self, agent: &Agent) -> bool {
        agent.operation_fence() >= self.fence
            && agent.conversation.last_seq >= self.cutoff_seq
            && agent.operation_lease().is_none_or(|lease| {
                lease.op_fence != self.fence
                    || (lease.op_id == self.operation_id && lease.op_kind == self.kind)
            })
    }
}

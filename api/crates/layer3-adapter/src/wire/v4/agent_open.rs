use super::FencedReceipt;
pub use cma_runtime_wire::wire::v4::agent_open::{
    AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, OpenAgentCompleteReceipt,
    OpenAgentCompleteRequest, OpenAgentSignInNotice, PreparedAgentResources,
    ReadOpenAgentNoticePayload, ReadOpenAgentNoticeReceipt, ReadOpenAgentNoticeRequest,
};

pub type OpenAgentCompleteResponse = FencedReceipt<OpenAgentCompleteReceipt>;
pub type ReadOpenAgentNoticeResponse = FencedReceipt<ReadOpenAgentNoticeReceipt>;

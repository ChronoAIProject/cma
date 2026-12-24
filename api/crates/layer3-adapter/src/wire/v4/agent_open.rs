use super::{FencedReceipt, FencedRequest};
pub use cma_runtime_wire::wire::v4::agent_open::{
    AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, OpenAgentCompleteReceipt,
    OpenAgentSignInNotice, PreparedAgentResources, ReadOpenAgentNoticePayload,
    ReadOpenAgentNoticeReceipt,
};

pub type OpenAgentCompleteRequest = FencedRequest<OpenAgentCompletePayload>;
pub type OpenAgentCompleteResponse = FencedReceipt<OpenAgentCompleteReceipt>;
pub type ReadOpenAgentNoticeRequest = FencedRequest<ReadOpenAgentNoticePayload>;
pub type ReadOpenAgentNoticeResponse = FencedReceipt<ReadOpenAgentNoticeReceipt>;

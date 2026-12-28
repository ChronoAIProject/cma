use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateAllocation {
    pub sandbox_id: String,
    pub allocation_id: String,
    pub operation_id: String,
    pub originating_fence: u64,
    pub runtime_generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllocationResource {
    Sandbox,
    Claim,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllocationObject {
    pub uid: String,
    pub resource_version: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AllocationSend {
    /// This invocation alone acquired permission to issue the POST.
    Send,
    /// A prior invocation may have sent the request. Only observation is allowed.
    Observe(Option<AllocationObject>),
    Refused,
    Closed,
}

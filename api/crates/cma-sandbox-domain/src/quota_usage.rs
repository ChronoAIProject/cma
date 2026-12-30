#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SandboxQuotaUsage {
    pub active: u64,
    pub retiring_charged: u64,
    pub retiring_released: u64,
}

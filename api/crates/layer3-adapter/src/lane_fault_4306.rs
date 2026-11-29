use serde::Deserialize;
use tokio::io::AsyncReadExt as _;

/// Operator-owned arm shared by the AM and runtime on the isolated lane.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arm {
    pub agent_id: String,
    pub turn_sequence: u64,
    pub runtime_generation: u64,
    pub former_instance: String,
    pub former_epoch: u64,
}

impl Arm {
    pub async fn read() -> Option<Self> {
        const MAX_ARM_BYTES: usize = 4096;
        let path = std::env::var_os("CHRONO_LANE_FAULT_4306_FILE")?;
        let mut file = tokio::fs::File::open(path)
            .await
            .ok()?
            .take(MAX_ARM_BYTES as u64 + 1);
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).await.ok()?;
        if bytes.len() > MAX_ARM_BYTES {
            return None;
        }
        let arm: Self = serde_json::from_slice(&bytes).ok()?;
        (arm.agent_id.starts_with("agt_")
            && arm.turn_sequence > 0
            && arm.runtime_generation > 0
            && !arm.former_instance.is_empty()
            && arm.former_epoch > 0)
            .then_some(arm)
    }
}

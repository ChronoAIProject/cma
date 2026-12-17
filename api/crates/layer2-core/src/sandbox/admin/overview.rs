use super::*;

/// Current inventory only. Historical allocation records survive sandbox removal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxOverview {
    pub running: u64,
    pub paused: u64,
    pub transitioning: u64,
    pub retiring: u64,
    pub failed: u64,
}

impl SandboxOverview {
    pub fn include(&mut self, status: SandboxStatus, count: u64) -> Result<(), SandboxStoreError> {
        use SandboxStatus::*;
        let bucket = match status {
            Active => &mut self.running,
            Paused => &mut self.paused,
            Provisioning | Pausing | Reviving | Rotating => &mut self.transitioning,
            Retiring => &mut self.retiring,
            Failed => &mut self.failed,
            Retired => return Ok(()),
        };
        *bucket = bucket
            .checked_add(count)
            .ok_or_else(|| SandboxStoreError::Corrupt("sandbox inventory count overflow".into()))?;
        Ok(())
    }
}

impl SandboxOperatorService {
    pub async fn sandbox_overview(
        &self,
        caller: &Caller,
    ) -> Result<SandboxOverview, OperatorError> {
        require(caller, Capability::ReadAllSandboxes)?;
        let counts = self
            .sandboxes
            .sandbox_overview()
            .await
            .map_err(OperatorError::from_sandbox_store)?;
        self.append(activity(caller, ActivityAction::Read, "sandboxes:overview"))
            .await?;
        Ok(counts)
    }
}

#[test]
fn sandbox_overview_counts_only_work_ready_sandboxes_as_running() {
    use SandboxStatus::*;
    let mut counts = SandboxOverview::default();
    for status in [
        Active,
        Paused,
        Provisioning,
        Pausing,
        Reviving,
        Rotating,
        Retiring,
        Failed,
        Retired,
    ] {
        counts.include(status, 2).unwrap();
    }
    assert_eq!(
        counts,
        SandboxOverview {
            running: 2,
            paused: 2,
            transitioning: 8,
            retiring: 2,
            failed: 2
        }
    );
    assert!(counts.include(Rotating, u64::MAX).is_err());
}

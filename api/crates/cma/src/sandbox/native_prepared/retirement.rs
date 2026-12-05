use layer2_core::sandbox::{WarmSandbox, WarmSandboxState};
use layer3_adapter::SandboxAdapter;

use super::rejected;

/// Native Claim/member cleanup is persisted before releasing its exact home.
pub(crate) async fn retire_step(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
) -> layer3_adapter::Result<WarmSandbox> {
    record.validate().map_err(|e| rejected(&e.to_string()))?;
    if record.state == WarmSandboxState::Retired {
        return Ok(record.clone());
    }
    if record.state != WarmSandboxState::Retiring {
        return Err(rejected(
            "native prepared cleanup requires durable retirement",
        ));
    }
    let mut next = record.clone();
    if let Some(home) = record.home.as_deref() {
        if home.native_pool.is_none() {
            return Err(rejected(
                "prepared cleanup requires exact native home authority",
            ));
        }
        if let Some(home) = super::super::home_native::next_cleanup(adapter, home).await? {
            next.home = Some(Box::new(home));
            return Ok(next);
        }
        let home = next.home.as_mut().expect("retained exact home");
        super::super::home::release_home(adapter, home).await?;
    }
    next.state = WarmSandboxState::Retired;
    Ok(next)
}

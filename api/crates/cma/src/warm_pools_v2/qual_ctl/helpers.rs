//! Option parsing, resume formatting, and coordinated release timing helpers for `qual_ctl`.
use std::time::Duration;

use cma_qualification::warm_pool::{WarmPoolResume, WarmPoolResumeCause};
use serde_json::{json, Value};

pub(super) fn arm_options(
    options: &[&str],
) -> Result<(Option<Duration>, Option<String>), &'static str> {
    let mut hold = None;
    let mut arm_id = None;
    for pair in options.chunks(2) {
        match pair {
            ["--hold-ms", millis] => {
                let millis: u64 = millis
                    .parse()
                    .map_err(|_| "--hold-ms takes whole milliseconds")?;
                hold = Some(Duration::from_millis(millis));
            }
            ["--arm-id", id] if valid_arm_id(id) => arm_id = Some((*id).to_owned()),
            _ => return Err("unknown or incomplete arm option"),
        }
    }
    Ok((hold, arm_id))
}

fn valid_arm_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

pub(super) fn seconds_within(text: &str, limit: Duration) -> Option<Duration> {
    let seconds = text.parse::<f64>().ok()?;
    (0.0..=limit.as_secs_f64())
        .contains(&seconds)
        .then(|| Duration::from_secs_f64(seconds))
}

/// What the holder measured when it resumed; release times only for a release.
pub(super) fn resume_view(resume: &WarmPoolResume) -> Value {
    let released = resume.cause == WarmPoolResumeCause::Released;
    json!({
        "resumed_at_ms": resume.resumed_at_ms,
        "resumed_mono_ms": resume.resumed_mono_ms,
        "held_ms": resume.held_ms,
        "released_at_ms": released.then_some(resume.resumed_at_ms),
        "released_mono_ms": released.then_some(resume.resumed_mono_ms),
    })
}

pub(super) async fn wait_until_epoch_ms(target_ms: u64) {
    let now_ms = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64)
    };
    let rem = target_ms.saturating_sub(now_ms()).min(10_000);
    if rem > 3 {
        tokio::time::sleep(Duration::from_millis(rem - 2)).await;
    }
    while now_ms() < target_ms {
        std::hint::spin_loop();
    }
}

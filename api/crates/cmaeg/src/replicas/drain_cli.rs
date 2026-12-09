use super::{
    config::Config,
    drain,
    operator_client::{self, Target},
};

/// Uses the serving process's existing key authority; disabled mode performs no IO.
pub async fn run() -> Result<(), &'static str> {
    run_with_target(None).await
}

pub(super) async fn run_with_target(target: Option<Target>) -> Result<(), &'static str> {
    if target.is_none() && !Config::from_env()?.enabled {
        return Ok(());
    }
    let config = operator_client::Config::from_env(target)?;
    let response = config
        .request(&operator_client::client()?, drain::PATH, Vec::new())
        .await?
        .send()
        .await
        .map_err(|_| "replica drain request failed")?;
    if response.status() != reqwest::StatusCode::NO_CONTENT {
        return Err("replica drain request refused");
    }
    Ok(())
}

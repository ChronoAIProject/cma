//! Definitions that move to `cma-pools`.

use super::*;

pub(in super::super) async fn next_home(
    adapter: &dyn SandboxAdapter,
    id: &SandboxId,
    current: Option<&SandboxHome>,
    policy: Option<&HomeVolumePolicy>,
) -> Result<Option<SandboxHome>, AdapterError> {
    let Some(home) = current else {
        return policy
            .map(|policy| {
                SandboxHome::reserve(id, policy.clone())
                    .map_err(|error| AdapterError::Rejected(error.to_string()))
            })
            .transpose();
    };
    home.validate(id)
        .map_err(|error| AdapterError::Rejected(error.to_string()))?;
    if home.released {
        return Err(AdapterError::Rejected(
            "released home cannot be provisioned again".into(),
        ));
    }
    if home
        .native_pool
        .as_ref()
        .is_some_and(|native| native.cleaned || native.cleanup.is_some())
    {
        return Err(AdapterError::Rejected(
            "native home is already retiring".into(),
        ));
    }
    let store = adapter.home_volumes().ok_or_else(|| {
        AdapterError::Unsupported("durable home storage is not configured".into())
    })?;
    if let Some(attachment) = home.attachment() {
        store.verify(&attachment).await?;
        return Ok(None);
    }
    if home.native_pool.is_some() {
        return super::super::home_native::next(adapter, home).await;
    }
    let receipt = store.prepare(&home.request).await?;
    let mut next = home.clone();
    next.bind(receipt)
        .map_err(|error| AdapterError::Rejected(error.to_string()))?;
    Ok(Some(next))
}

pub(in super::super) async fn release_home(
    adapter: &dyn SandboxAdapter,
    home: &mut SandboxHome,
) -> Result<(), AdapterError> {
    if !home.released {
        if home
            .native_pool
            .as_ref()
            .is_some_and(|native| !native.cleaned)
        {
            return Err(AdapterError::Rejected(
                "native claim and Pod cleanup must finish before home release".into(),
            ));
        }
        let store = adapter.home_volumes().ok_or_else(|| {
            AdapterError::Unsupported("durable home storage is not configured".into())
        })?;
        if let Some(attachment) = home.attachment() {
            store.remove_captures(&attachment).await?;
        }
        store.remove(&home.request, home.receipt.as_ref()).await?;
        home.released = true;
    }
    Ok(())
}

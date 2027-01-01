use super::adapter::Refusal;
use super::adapter_access::{
    file_target, read_budget, readiness, runtime_scope, write_digest, Readiness,
};
use cma_runtime_wire::{
    agent_filesystem::*,
    browser::{BrowserReceipt, BrowserRequest},
    browser_control::{BrowserControlReceipt, BrowserControlRequest},
    home_volume::HomeVolumePolicy,
    runtime_failure::WireValueError,
    runtime_status::RuntimeStatus,
    wire::{RequestFrame, ResponseFrame},
};
use std::future::Future;

/// An owned state snapshot, including the home used for a provider-bound read.
pub trait FileState: Send + Sync {
    type Home: Sync;
    fn identity(&self) -> (&str, u64);
    fn home(&self) -> Option<&Self::Home>;
    fn policy(home: &Self::Home) -> &HomeVolumePolicy;
}

/// The caller supplies one handle-bound transport. The driver controls when each effect runs.
pub trait Access: Sync {
    type State: FileState;
    type Error: From<WireValueError> + From<Refusal> + Send;
    fn known(&self) -> impl Future<Output = Result<Self::State, Self::Error>> + Send;
    fn status(&self) -> impl Future<Output = Result<RuntimeStatus, Self::Error>> + Send;
    fn exchange(
        &self,
        frame: RequestFrame,
    ) -> impl Future<Output = Result<ResponseFrame, Self::Error>> + Send;
    fn read_bound(
        &self,
        home: &<Self::State as FileState>::Home,
        request: &AgentFileReadRequest,
    ) -> impl Future<Output = Result<Option<AgentFileReadReceipt>, Self::Error>> + Send;
    fn read_status(&self) -> impl Future<Output = Result<RuntimeStatus, Self::Error>> + Send;
    fn read_exchange(
        &self,
        frame: RequestFrame,
    ) -> impl Future<Output = Result<ResponseFrame, Self::Error>> + Send;
    fn check_content(
        &self,
        receipt: &AgentFileReadReceipt,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

// formal: blocked — Wire identity validation uses Unicode tables. | cma_runtime_wire::agent_filesystem::valid_identity | Only an admitted boot can proceed to adapter_access::runtime_scope on the retained sandbox and generation. | hosted_files::identity_checks_the_retained_generation
fn validate_identity<E: From<Refusal>>(
    state: &impl FileState,
    sandbox_id: &str,
    generation: u64,
    boot_id: &str,
) -> Result<(), E> {
    if !valid_identity(sandbox_id, generation, boot_id)
        || !runtime_scope(state.identity(), (sandbox_id, generation))
    {
        return Err(Refusal::Rejected("filesystem request does not name this runtime").into());
    }
    Ok(())
}

// formal: blocked — Read the original Wire status at the post-probe boundary. | Wire RuntimeStatus and caller error | adapter_access::readiness preserves capability precedence and rejects an old boot. | hosted_files::stale_boot_cannot_use_files
fn ready<E: From<Refusal>>(
    status: &RuntimeStatus,
    requested: &str,
    feature: bool,
    unavailable: Refusal,
    changed: &'static str,
) -> Result<(), E> {
    match readiness(
        feature,
        &status.boot_id,
        requested,
        status.credential_ready,
        status.restore_pending,
    ) {
        Readiness::Unsupported => Err(unavailable.into()),
        Readiness::Stale => Err(Refusal::Rejected(changed).into()),
        Readiness::Ready => Ok(()),
    }
}

// formal: blocked — Read the policy of the exact mounted volume from Wire. | HomeVolumePolicy::mounts_full_home | Preserve the original Home reference for the binding and require adapter_access::runtime_scope before dispatch. | hosted_files::stale_boot_cannot_use_files
fn full_home<S: FileState, E: From<Refusal>>(state: &S) -> Result<&S::Home, E> {
    let home = state.home().ok_or_else(unsupported)?;
    if !S::policy(home).mounts_full_home() {
        return Err(unsupported().into());
    }
    Ok(home)
}

// formal: no decision — Preserve the unsupported diagnostic for every filesystem operation.
fn unsupported() -> Refusal {
    Refusal::Unsupported(
        "filesystem access requires a current runtime with the complete persistent home",
    )
}

// formal: blocked — Keep the retained runtime check in the original browser_control order. | Transport Future and Wire response | adapter_access::runtime_scope and adapter_access::readiness fence effect dispatch on the inspected boot. | hosted_files::stale_boot_cannot_use_files
pub async fn browser_control<A: Access>(
    runtime: &A,
    request: &BrowserControlRequest,
) -> Result<BrowserControlReceipt, A::Error> {
    let state = runtime.known().await?;
    validate_identity::<A::Error>(
        &state,
        &request.sandbox_id,
        request.runtime_generation,
        &request.boot_id,
    )?;
    if !request.valid() {
        return Err(Refusal::Rejected("browser_control_invalid").into());
    }
    let status = runtime.status().await?;
    ready::<A::Error>(
        &status,
        &request.boot_id,
        status.agent_browser,
        Refusal::Unsupported("browser control is unavailable"),
        "browser runtime identity changed",
    )?;
    match runtime
        .exchange(RequestFrame::BrowserControl(request.clone()))
        .await?
    {
        ResponseFrame::BrowserControl(receipt) => Ok(receipt),
        _ => unreachable!("exchange verifies response operation"),
    }
}

// formal: blocked — Keep the retained runtime check in the original browser order. | Transport Future and Wire response | adapter_access::runtime_scope and adapter_access::readiness fence effect dispatch on the inspected boot. | hosted_files::stale_boot_cannot_use_files
pub async fn browser<A: Access>(
    runtime: &A,
    request: &BrowserRequest,
) -> Result<BrowserReceipt, A::Error> {
    let state = runtime.known().await?;
    validate_identity::<A::Error>(
        &state,
        &request.sandbox_id,
        request.runtime_generation,
        &request.boot_id,
    )?;
    let status = runtime.status().await?;
    ready::<A::Error>(
        &status,
        &request.boot_id,
        status.agent_browser,
        Refusal::Unsupported("runtime browser observation is unavailable"),
        "browser runtime identity changed",
    )?;
    match runtime
        .exchange(RequestFrame::Browser(request.clone()))
        .await?
    {
        ResponseFrame::Browser(receipt) => Ok(receipt),
        _ => unreachable!("exchange verifies response operation"),
    }
}

// formal: blocked — Keep the retained runtime check in the original list_files order. | Transport Future and Wire response | adapter_access::runtime_scope and adapter_access::readiness fence effect dispatch on the inspected boot. | hosted_files::stale_boot_cannot_use_files
pub async fn list_files<A: Access>(
    runtime: &A,
    request: &AgentFileListRequest,
) -> Result<AgentFileListReceipt, A::Error> {
    if !valid_path(&request.path) {
        return Err(Refusal::Rejected("filesystem path is invalid").into());
    }
    let state = runtime.known().await?;
    full_home::<_, A::Error>(&state)?;
    let status = runtime.status().await?;
    validate_identity::<A::Error>(
        &state,
        &request.sandbox_id,
        request.runtime_generation,
        &request.boot_id,
    )?;
    ready::<A::Error>(
        &status,
        &request.boot_id,
        status.agent_filesystem,
        unsupported(),
        "runtime is not ready for filesystem access",
    )?;
    let response = runtime
        .exchange(RequestFrame::ListAgentFiles(request.clone()))
        .await?;
    match response {
        ResponseFrame::ListAgentFiles(receipt) => Ok(receipt),
        _ => unreachable!("exchange verifies response operation"),
    }
}

// formal: blocked — Keep the retained runtime check in the original read_file order. | Transport Future and Wire response | adapter_access::runtime_scope and adapter_access::readiness fence effect dispatch on the inspected boot. | hosted_files::stale_boot_cannot_use_files
pub async fn read_file<A: Access>(
    runtime: &A,
    request: &AgentFileReadRequest,
) -> Result<AgentFileReadReceipt, A::Error> {
    if !valid_path(&request.path) || !read_budget(request.max_bytes, MAX_AGENT_FILE_BYTES) {
        return Err(Refusal::Rejected("filesystem read request is invalid").into());
    }
    let state = runtime.known().await?;
    let home = full_home::<_, A::Error>(&state)?;
    validate_identity::<A::Error>(
        &state,
        &request.sandbox_id,
        request.runtime_generation,
        &request.boot_id,
    )?;
    if let Some(receipt) = runtime.read_bound(home, request).await? {
        return Ok(receipt);
    }
    let status = runtime.read_status().await?;
    ready::<A::Error>(
        &status,
        &request.boot_id,
        status.agent_filesystem,
        unsupported(),
        "runtime is not ready for filesystem access",
    )?;
    let response = runtime
        .read_exchange(RequestFrame::ReadAgentFile(request.clone()))
        .await?;
    match response {
        ResponseFrame::ReadAgentFile(receipt) => {
            runtime.check_content(&receipt).await?;
            Ok(receipt)
        }
        _ => unreachable!("exchange verifies response operation"),
    }
}

// formal: blocked — Keep the retained runtime check in the original write_file order. | Transport Future and Wire response | adapter_access::runtime_scope and adapter_access::readiness fence effect dispatch on the inspected boot. | hosted_files::stale_boot_cannot_use_files
pub async fn write_file<A: Access>(
    runtime: &A,
    request: &AgentFileWriteRequest,
) -> Result<AgentFileWriteReceipt, A::Error> {
    if !valid_path(&request.path)
        || !file_target(&request.path)
        || !write_digest(request.expected_sha256.as_deref())
    {
        return Err(Refusal::Rejected("filesystem write request is invalid").into());
    }
    request.content()?;
    require_file_mutation_runtime(
        runtime,
        &request.sandbox_id,
        request.runtime_generation,
        &request.boot_id,
    )
    .await?;
    let response = runtime
        .exchange(RequestFrame::WriteAgentFile(request.clone()))
        .await?;
    match response {
        ResponseFrame::WriteAgentFile(receipt) => Ok(receipt),
        _ => unreachable!("exchange verifies response operation"),
    }
}

// formal: blocked — Keep the retained runtime check in the original delete_file order. | Transport Future and Wire response | adapter_access::runtime_scope and adapter_access::readiness fence effect dispatch on the inspected boot. | hosted_files::stale_boot_cannot_use_files
pub async fn delete_file<A: Access>(
    runtime: &A,
    request: &AgentFileDeleteRequest,
) -> Result<AgentFileDeleteReceipt, A::Error> {
    if !valid_path(&request.path) || !file_target(&request.path) {
        return Err(Refusal::Rejected("filesystem delete path is invalid").into());
    }
    require_file_mutation_runtime(
        runtime,
        &request.sandbox_id,
        request.runtime_generation,
        &request.boot_id,
    )
    .await?;
    let response = runtime
        .exchange(RequestFrame::DeleteAgentFile(request.clone()))
        .await?;
    match response {
        ResponseFrame::DeleteAgentFile(receipt) => Ok(receipt),
        _ => unreachable!("exchange verifies response operation"),
    }
}

// formal: blocked — Keep the retained runtime check in the original rename_file order. | Transport Future and Wire response | adapter_access::runtime_scope and adapter_access::readiness fence effect dispatch on the inspected boot. | hosted_files::stale_boot_cannot_use_files
pub async fn rename_file<A: Access>(
    runtime: &A,
    request: &AgentFileRenameRequest,
) -> Result<AgentFileRenameReceipt, A::Error> {
    if !request.valid_paths() {
        return Err(Refusal::Rejected("filesystem rename paths are invalid").into());
    }
    require_file_mutation_runtime(
        runtime,
        &request.sandbox_id,
        request.runtime_generation,
        &request.boot_id,
    )
    .await?;
    match runtime
        .exchange(RequestFrame::RenameAgentFile(request.clone()))
        .await?
    {
        ResponseFrame::RenameAgentFile(receipt) => Ok(receipt),
        _ => unreachable!("exchange verifies response operation"),
    }
}

// formal: blocked — Check the retained home before asking the live process. | RuntimeStatus provider Future | adapter_access::readiness and adapter_access::runtime_scope must both succeed before mutation. | hosted_files::stale_boot_cannot_use_files
async fn require_file_mutation_runtime<A: Access>(
    runtime: &A,
    sandbox_id: &str,
    generation: u64,
    boot_id: &str,
) -> Result<(), A::Error> {
    let state = runtime.known().await?;
    full_home::<_, A::Error>(&state)?;
    let status = runtime.status().await?;
    validate_identity::<A::Error>(&state, sandbox_id, generation, boot_id)?;
    ready::<A::Error>(
        &status,
        boot_id,
        status.agent_filesystem,
        unsupported(),
        "runtime is not ready for filesystem access",
    )?;
    Ok(())
}

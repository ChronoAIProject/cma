//! Retain the original managed context data and owner text across refresh.

use super::managed_context_policy::{
    managed_guidance_history_allowed, managed_guidance_size, managed_prefix_offset,
    managed_prefix_selection,
};

pub mod binding;
pub mod guidance_admission;
pub mod instructions_admission;
pub mod receipt;
pub mod receipt_admission;
pub mod receipt_policy;
pub mod relocation_policy;
pub mod transport;
pub mod transport_admission;
pub mod transport_goal;
pub mod transport_goal_admission;

pub struct Binding<Backend, Handle, Identity, Transport, Access, Provider> {
    pub backend: Backend,
    pub handle: Handle,
    pub identity: Identity,
    pub path: String,
    pub cwd: String,
    pub tools: Vec<serde_json::Value>,
    pub installed_transport: std::sync::RwLock<Option<Transport>>,
    pub access: Option<Access>,
    pub provider: Option<Provider>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuidanceRefusal {
    History,
    Capacity,
}

// formal: blocked — Observe the original UTF-8 history, exact prefixes and replacement capacity. | String and UTF-8 slicing | Keep byte order, longest matching prefix and the no-change result. | managed_context_relocation::prefix_replacement_preserves_exact_owner_bytes_and_replay_does_not_duplicate
pub fn replace_managed_prefix(
    original: &str,
    guidance: &str,
    previous: &[String],
) -> Result<Option<String>, GuidanceRefusal> {
    let mut history = [&[][..]; 8];
    let observed = previous.len().min(history.len());
    for (bytes, prefix) in history.iter_mut().zip(previous) {
        *bytes = prefix.as_bytes();
    }
    if !managed_guidance_history_allowed(previous.len(), &history[..observed]) {
        return Err(GuidanceRefusal::History);
    }
    let mut lengths = [None; 9];
    let mut offsets = [None; 9];
    for (index, prefix) in previous
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(guidance))
        .enumerate()
    {
        let offset = managed_prefix_offset(original.as_bytes(), prefix.as_bytes());
        if offset.is_some() {
            lengths[index] = Some(prefix.len());
            offsets[index] = offset;
        }
    }
    let owner = managed_prefix_selection(&lengths)
        .and_then(|index| offsets[index])
        .map_or(original, |start| &original[start..]);
    let Some(bytes) = managed_guidance_size(guidance.len(), owner.len()) else {
        return Err(GuidanceRefusal::Capacity);
    };
    let mut updated = String::with_capacity(bytes);
    updated.push_str(guidance);
    if !owner.is_empty() {
        updated.push_str("\n\n");
        updated.push_str(owner);
    }
    Ok((updated != original).then_some(updated))
}

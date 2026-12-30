//! Measured stream registration from a retained allocated stream.

use super::{
    records::{Authority, MeasuredStream},
    MeasuredFormatError,
};
use crate::usage_export::{
    allocated_payload::billing_id,
    completeness_rules::retained_text_matches,
    measured_discovery_rules::{
        discovery_authority_matches, discovery_minute, discovery_positions,
    },
    records::Stream,
};
use cma_types::operation_keys::DeterministicKeyTree;

pub use crate::usage_export::measured_discovery_rules::discovery_full_page;

// formal: core — discovery_minute computes the first eligible minute before building the Serde record. | measured_usage::measured_discovery_preserves_authority_and_start
pub fn initial_authority(
    namespace: &str,
    owner_issuer: &str,
    now: u64,
) -> Result<Authority, MeasuredFormatError> {
    Ok(Authority {
        namespace: namespace.into(),
        owner_issuer: owner_issuer.into(),
        capture_start: discovery_minute(now).map_err(|_| MeasuredFormatError::Corrupt)?,
        after: None,
    })
}

// formal: core — Apply discovery_authority_matches to retained Serde authority fields. | measured_usage::measured_discovery_preserves_authority_and_start
pub fn authority_matches(authority: &Authority, namespace: &str, owner_issuer: &str) -> bool {
    discovery_authority_matches(
        &authority.namespace,
        &authority.owner_issuer,
        namespace,
        owner_issuer,
        authority.capture_start,
    )
}

// formal: core — The retained Serde records supply their exact issuer fields to retained_text_matches. | measured_usage::measured_discovery_preserves_authority_and_start
pub fn source_issuer_matches(authority: &Authority, source: &Stream) -> bool {
    retained_text_matches(Some(&source.owner_issuer), &authority.owner_issuer)
}

// formal: blocked — DeterministicKeyTree derives the stream identifier and Serde provides the retained source. discovery_minute and discovery_positions prove initialization. | measured_usage::measured_discovery_preserves_authority_and_start
pub fn initialize_stream(
    authority: &Authority,
    source: Stream,
) -> Result<(String, MeasuredStream), MeasuredFormatError> {
    let rounded =
        discovery_minute(source.capture_start).map_err(|_| MeasuredFormatError::Corrupt)?;
    let positions = discovery_positions(authority.capture_start, rounded);
    let identity = DeterministicKeyTree::new(&source.id, &source.source_epoch, 0);
    let stream = MeasuredStream {
        id: billing_id(&identity, "measured-stream", &source.namespace),
        source_stream: source.id.clone(),
        source_epoch: source.source_epoch,
        namespace: source.namespace,
        owner: source.owner,
        owner_issuer: source.owner_issuer,
        sandbox_id: source.sandbox_id,
        capture_start: positions.next,
        tracking_started_at: source.tracking_started_at,
        next_minute: positions.next,
        replay_minute: positions.replay,
        sequence: 0,
        previous_digest: None,
        replay_turn: positions.replay_turn,
    };
    Ok((source.id, stream))
}

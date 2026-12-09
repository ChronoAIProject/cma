//! Small snapshots live in the target; larger ones use two encrypted slots.
//! Only an inactive slot is changed, and the target CAS publishes the snapshot.
use super::{
    model::{BODY_CHUNK, MAX_BODY},
    replay_projection::ReplayProjection,
    storage::{bytes, hash, identifier},
    ExecutionError, Journal, Lease, TargetState,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
const KIND: &str = "ordinary_route_projection_v1";
const INLINE_BYTES: usize = 2048;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProjectionReference {
    slot: u8,
    hash: String,
    len: usize,
    versions: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inline: Option<String>,
}
impl ProjectionReference {
    pub(super) fn is_inline(&self) -> bool {
        self.inline.is_some()
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Chunk {
    kind: String,
    target: String,
    root: String,
    request_hash: String,
    response_id: String,
    projection_hash: String,
    retained_until: i64,
    slot: u8,
    index: usize,
    count: usize,
    data: String,
}
pub(super) struct PreparedProjection {
    encoded: Vec<u8>,
    response_id: String,
    target: String,
    root: String,
    version: u64,
}
impl PreparedProjection {
    pub(super) fn new(
        projection: &ReplayProjection,
        state: &TargetState,
    ) -> Result<Self, ExecutionError> {
        projection.validate_state(state)?;
        let encoded = bytes(projection)?;
        if encoded.is_empty() || encoded.len() > MAX_BODY {
            return Err(ExecutionError::Invalid);
        }
        Ok(Self {
            encoded,
            response_id: projection.response_id.clone(),
            target: state.id.clone(),
            root: state.root.clone(),
            version: state.version,
        })
    }
}

impl Journal {
    pub(super) async fn save_projection(
        &self,
        lease: &mut Lease,
        projection: &ReplayProjection,
    ) -> Result<(), ExecutionError> {
        let reference = self.stage_projection(lease, projection).await?;
        self.guard(lease).await?;
        let mut next = lease.state.clone();
        next.projection = Some(reference);
        self.commit(lease, next).await
    }

    pub(super) async fn stage_projection(
        &self,
        lease: &mut Lease,
        projection: &ReplayProjection,
    ) -> Result<ProjectionReference, ExecutionError> {
        let prepared = PreparedProjection::new(projection, &lease.state)?;
        self.stage_prepared_projection(lease, &prepared).await
    }

    pub(super) async fn stage_prepared_projection(
        &self,
        lease: &mut Lease,
        prepared: &PreparedProjection,
    ) -> Result<ProjectionReference, ExecutionError> {
        if prepared.target != lease.state.id
            || prepared.root != lease.state.root
            || prepared.version != lease.state.version
            || !matches!(&lease.state.phase, super::Phase::Accepted { response_id, .. } if response_id == &prepared.response_id)
        {
            return Err(ExecutionError::Invalid);
        }
        let encoded = &prepared.encoded;

        let slot = match &lease.state.projection {
            None => 0,
            Some(previous) if previous.slot <= 1 => 1 - previous.slot,
            Some(_) => return Err(ExecutionError::Corrupt),
        };
        let mut reference = ProjectionReference {
            slot,
            hash: hash(encoded),
            len: encoded.len(),
            versions: Vec::new(),
            inline: None,
        };
        if encoded.len() <= INLINE_BYTES {
            reference.inline = Some(STANDARD.encode(encoded));
            return Ok(reference);
        }
        for (index, data) in encoded.chunks(BODY_CHUNK).enumerate() {
            self.refresh_projection_lease(lease).await?;
            let state = &lease.state;
            let id = chunk_id(state, slot, index);
            let previous = self.read::<Chunk>(&id).await?;
            if let Some((chunk, _)) = &previous {
                validate_chunk(chunk, state, slot, index, &prepared.response_id)?;
            }
            self.guard(lease).await?;
            let chunk = Chunk {
                kind: KIND.into(),
                target: state.id.clone(),
                root: state.root.clone(),
                request_hash: state.request_hash.clone(),
                response_id: prepared.response_id.clone(),
                projection_hash: reference.hash.clone(),
                retained_until: state.retained_until,
                slot,
                index,
                count: encoded.len().div_ceil(BODY_CHUNK),
                data: STANDARD.encode(data),
            };
            reference.versions.push(
                self.write(
                    &id,
                    &state.owner,
                    state.retained_until,
                    &chunk,
                    previous.map(|(_, version)| version),
                )
                .await?,
            );
        }
        Ok(reference)
    }
    pub(super) async fn load_projection(
        &self,
        lease: &Lease,
    ) -> Result<Option<ReplayProjection>, ExecutionError> {
        self.guard(lease).await?;
        let projection = self.load_retained_projection(&lease.state).await?;
        self.guard(lease).await?;
        Ok(projection)
    }

    pub(super) async fn load_retained_projection(
        &self,
        state: &TargetState,
    ) -> Result<Option<ReplayProjection>, ExecutionError> {
        let Some(reference) = &state.projection else {
            return Ok(None);
        };
        if reference.slot > 1 || !(1..=MAX_BODY).contains(&reference.len) {
            return Err(ExecutionError::Corrupt);
        }
        if let Some(encoded) = &reference.inline {
            if reference.len > INLINE_BYTES
                || encoded.len() != reference.len.div_ceil(3) * 4
                || !reference.versions.is_empty()
            {
                return Err(ExecutionError::Corrupt);
            }
            let encoded = STANDARD
                .decode(encoded)
                .map_err(|_| ExecutionError::Corrupt)?;
            let projection = decode_projection(reference, &encoded, state)?;
            return Ok(Some(projection));
        }
        if reference.versions.len() != reference.len.div_ceil(BODY_CHUNK) {
            return Err(ExecutionError::Corrupt);
        }
        let response_id = match &state.phase {
            super::Phase::Accepted { response_id, .. }
            | super::Phase::Completed { response_id, .. } => response_id,
            _ => return Err(ExecutionError::Invalid),
        };
        let mut encoded = Vec::with_capacity(reference.len);
        for (index, expected_version) in reference.versions.iter().enumerate() {
            let (chunk, version) = self
                .read::<Chunk>(&chunk_id(state, reference.slot, index))
                .await?
                .ok_or(ExecutionError::Corrupt)?;
            validate_chunk(&chunk, state, reference.slot, index, response_id)?;
            if version != *expected_version
                || chunk.projection_hash != reference.hash
                || chunk.count != reference.versions.len()
            {
                return Err(ExecutionError::Corrupt);
            }
            let decoded = STANDARD
                .decode(chunk.data)
                .map_err(|_| ExecutionError::Corrupt)?;
            if decoded.len() != (reference.len - index * BODY_CHUNK).min(BODY_CHUNK) {
                return Err(ExecutionError::Corrupt);
            }
            encoded.extend(decoded);
        }
        let projection = decode_projection(reference, &encoded, state)?;
        Ok(Some(projection))
    }
    async fn refresh_projection_lease(&self, lease: &mut Lease) -> Result<(), ExecutionError> {
        if lease.state.ownership.until - (self.clock)() <= 10 {
            self.renew(lease).await
        } else {
            Ok(())
        }
    }
}
fn decode_projection(
    reference: &ProjectionReference,
    encoded: &[u8],
    state: &TargetState,
) -> Result<ReplayProjection, ExecutionError> {
    if encoded.len() != reference.len || hash(encoded) != reference.hash {
        return Err(ExecutionError::Corrupt);
    }
    let projection: ReplayProjection =
        serde_json::from_slice(encoded).map_err(|_| ExecutionError::Corrupt)?;
    projection.validate_state(state)?;
    Ok(projection)
}
fn validate_chunk(
    chunk: &Chunk,
    state: &TargetState,
    slot: u8,
    index: usize,
    response_id: &str,
) -> Result<(), ExecutionError> {
    if chunk.kind != KIND
        || chunk.target != state.id
        || chunk.root != state.root
        || chunk.request_hash != state.request_hash
        || chunk.retained_until != state.retained_until
        || chunk.response_id != response_id
        || chunk.slot != slot
        || chunk.index != index
    {
        return Err(ExecutionError::Corrupt);
    }
    Ok(())
}
fn chunk_id(state: &TargetState, slot: u8, index: usize) -> String {
    identifier(&(
        KIND,
        &state.id,
        &state.root,
        &state.request_hash,
        slot,
        index,
    ))
}

#[cfg(test)]
#[path = "projection_inline_tests.rs"]
mod inline_tests;

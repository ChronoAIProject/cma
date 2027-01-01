//! Durable released-default authority for one deployment, per runtime lane.
//!
//! These are pure transitions. A store applies each one in a single
//! transaction against the exact record it read, so a promotion, a freeze and
//! every first admission of new work are serialized on the lane document.

use crate::runtime_image::pinned_image;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("released_runtime_spec.rs");

use serde::{Deserialize, Serialize};

/// The deployment-owned runtime lanes. Custom and Image Manager images are
/// never released defaults.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Hash)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ReleasedLane {
    Agent,
    Machine,
}

impl ReleasedLane {
    /// Select from the caller's captured release without falling back across lanes.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures lane_version(self, agent, machine, r)))]
    pub fn version_in<'a>(self, agent: &'a str, machine: Option<&'a str>) -> Option<&'a str> {
        let selected = match self {
            Self::Agent => Some(agent),
            Self::Machine => machine,
        };
        match selected {
            Some(version) if !version.is_empty() => Some(version),
            _ => None,
        }
    }
}

/// The image new work in a lane is admitted against.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ActiveRelease {
    pub image: String,
    /// Advances once per promotion. Admissions fence on it, so candidate
    /// observations never conflict with ordinary new work.
    pub revision: u64,
    pub promoted_at: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum CandidateState {
    Preparing,
    Ready,
    Refused { reason: String },
}

/// A verified pointer target being prepared; it serves nothing until promoted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CandidateRelease {
    pub image: String,
    pub observation_id: String,
    pub state: CandidateState,
    pub since: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ReleasedLaneRecord {
    pub lane: ReleasedLane,
    /// Advances on every change to this record.
    pub revision: u64,
    pub active: ActiveRelease,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub candidate: Option<CandidateRelease>,
    pub frozen: bool,
    /// Bumped by every fenced admission so it conflicts with a promotion.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub admissions: u64,
}

/// The exact committed transition, kept so an unknown acknowledgement can be
/// resolved even after a later promotion.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ReleasedTransition {
    pub lane: ReleasedLane,
    pub from_revision: u64,
    pub to_revision: u64,
    pub from_image: String,
    pub to_image: String,
    pub observation_id: String,
    pub at: String,
}

/// Everything a promotion was decided on. The store re-checks each at commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromotionEvidence {
    pub image: String,
    pub observation_id: String,
    pub lane_revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum ReleasedRuntimeRefusal {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the lane changed since this decision was made")
    )]
    Stale,
    #[cfg_attr(not(verus_keep_ghost), error("the lane is frozen"))]
    Frozen,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the candidate is not ready for promotion")
    )]
    NotReady,
    #[cfg_attr(not(verus_keep_ghost), error("the released runtime record is invalid"))]
    Invalid,
}

use ReleasedRuntimeRefusal as Refusal;

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl ReleasedLaneRecord {
    /// The first record of a lane: its verified environment pin is active.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures release_bootstrap(lane, image, at, r)))]
    pub fn bootstrap(lane: ReleasedLane, image: String, at: &str) -> Result<Self, Refusal> {
        let record = Self {
            lane,
            revision: 1,
            active: ActiveRelease {
                image,
                revision: 1,
                promoted_at: at.to_owned(),
            },
            candidate: None,
            frozen: true,
            admissions: 0,
        };
        record.validate()?;
        Ok(record)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures validate_release(self, r)))]
    pub fn validate(&self) -> Result<(), Refusal> {
        let candidate_ok = match &self.candidate {
            Some(candidate) => {
                pinned_image(candidate.image.as_str())
                    && candidate.image.as_str() != self.active.image.as_str()
                    && !candidate.observation_id.is_empty()
            }
            None => true,
        };
        if self.revision == 0
            || self.active.revision == 0
            || !pinned_image(self.active.image.as_str())
            || !candidate_ok
        {
            return Err(Refusal::Invalid);
        }
        Ok(())
    }

    /// Fence the first durable admission of new work against a promotion.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures release_admission(self, image, active_revision, r)))]
    pub fn admit_release(&self, image: &str, active_revision: u64) -> Result<Self, Refusal> {
        if self.active.image.as_str() != image || self.active.revision != active_revision {
            return Err(Refusal::Stale);
        }
        let mut next = self.clone();
        next.admissions = next.admissions.checked_add(1).ok_or(Refusal::Invalid)?;
        Ok(next)
    }

    /// Record a resolved, verified pointer target. The active image clears any
    /// candidate; a new image supersedes the previous candidate.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures observe_release(self, image, observation_id, at, r)))]
    pub fn observe(
        &self,
        image: String,
        observation_id: String,
        at: &str,
    ) -> Result<Self, Refusal> {
        if self.frozen {
            return Err(Refusal::Frozen);
        }
        let mut next = self.clone();
        if image.as_str() == self.active.image.as_str() {
            next.candidate = None;
        } else if matches!(&self.candidate, Some(candidate) if candidate.image.as_str() == image.as_str())
        {
            return Ok(self.clone());
        } else {
            next.candidate = Some(CandidateRelease {
                image,
                observation_id,
                state: CandidateState::Preparing,
                since: at.to_owned(),
            });
        }
        if next.candidate.is_none() && self.candidate.is_none() {
            return Ok(self.clone());
        }
        next.revision = next.revision.checked_add(1).ok_or(Refusal::Invalid)?;
        next.validate()?;
        Ok(next)
    }

    /// Move the exact observed candidate to `state`; anything else is stale.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures release_settlement(self, observation_id, state, r)))]
    pub fn settle(&self, observation_id: &str, state: CandidateState) -> Result<Self, Refusal> {
        if self.frozen {
            return Err(Refusal::Frozen);
        }
        let Some(candidate) = &self.candidate else {
            return Err(Refusal::Stale);
        };
        if candidate.observation_id.as_str() != observation_id {
            return Err(Refusal::Stale);
        }
        let mut next = self.clone();
        next.candidate = Some(CandidateRelease {
            state,
            ..candidate.clone()
        });
        next.revision = next.revision.checked_add(1).ok_or(Refusal::Invalid)?;
        Ok(next)
    }

    /// Explicit operator enable after cutover to compatible writers. The
    /// persistence layer still checks the ready writer cohort for each decision.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures enable_release(self, r)))]
    pub fn enable_following(&self) -> Result<Self, Refusal> {
        if !self.frozen {
            return Ok(self.clone());
        }
        let mut next = self.clone();
        next.frozen = false;
        next.revision = next.revision.checked_add(1).ok_or(Refusal::Invalid)?;
        Ok(next)
    }

    /// Keep the active release serving while invalidating any decision made by
    /// a resolver before this operator action.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures freeze_release(self, r)))]
    pub fn freeze(&self) -> Result<Self, Refusal> {
        if self.frozen {
            return Ok(self.clone());
        }
        let mut next = self.clone();
        next.frozen = true;
        next.revision = next.revision.checked_add(1).ok_or(Refusal::Invalid)?;
        Ok(next)
    }

    /// Forget a frozen candidate only after the store confirms its target is settled.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures clear_release(self, r)))]
    pub fn clear_frozen_candidate(&self) -> Result<Self, Refusal> {
        if !self.frozen {
            return Err(Refusal::Stale);
        }
        let mut next = self.clone();
        next.candidate = None;
        next.revision = next.revision.checked_add(1).ok_or(Refusal::Invalid)?;
        Ok(next)
    }

    /// Promote the exact ready candidate the evidence names.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures promote_release(self, evidence, at, r)))]
    pub fn promote(
        &self,
        evidence: &PromotionEvidence,
        at: &str,
    ) -> Result<(Self, ReleasedTransition), Refusal> {
        if self.frozen {
            return Err(Refusal::Frozen);
        }
        if self.revision != evidence.lane_revision {
            return Err(Refusal::Stale);
        }
        let candidate = self.candidate.as_ref().ok_or(Refusal::NotReady)?;
        if candidate.image.as_str() != evidence.image.as_str()
            || candidate.observation_id.as_str() != evidence.observation_id.as_str()
        {
            return Err(Refusal::Stale);
        }
        if !matches!(candidate.state, CandidateState::Ready) {
            return Err(Refusal::NotReady);
        }
        let mut next = self.clone();
        next.active = ActiveRelease {
            image: candidate.image.clone(),
            revision: self
                .active
                .revision
                .checked_add(1)
                .ok_or(Refusal::Invalid)?,
            promoted_at: at.to_owned(),
        };
        next.candidate = None;
        next.revision = next.revision.checked_add(1).ok_or(Refusal::Invalid)?;
        next.validate()?;
        let transition = ReleasedTransition {
            lane: self.lane,
            from_revision: self.active.revision,
            to_revision: next.active.revision,
            from_image: self.active.image.clone(),
            to_image: next.active.image.clone(),
            observation_id: candidate.observation_id.clone(),
            at: at.to_owned(),
        };
        Ok((next, transition))
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ReleasedLane { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ReleasedLane { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ActiveRelease { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ActiveRelease { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CandidateState { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CandidateState { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CandidateRelease { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CandidateRelease { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ReleasedLaneRecord { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ReleasedLaneRecord { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ReleasedTransition { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ReleasedTransition { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for ReleasedRuntimeRefusal { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for ReleasedRuntimeRefusal {}

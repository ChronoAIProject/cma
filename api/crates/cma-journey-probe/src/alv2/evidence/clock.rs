use super::super::types::*;
use super::{Error, Result};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Elapsed {
    pub lower_ns: i128,
    pub upper_ns: i128,
}

impl Elapsed {
    pub fn strictly_ordered(self) -> Verdict {
        if self.lower_ns > 0 {
            Verdict::Pass
        } else if self.upper_ns <= 0 {
            Verdict::Fail
        } else {
            Verdict::Blocked
        }
    }

    pub fn at_most(self, limit: Ns) -> Verdict {
        if self.upper_ns < 0 || self.lower_ns > limit.get() as i128 {
            Verdict::Fail
        } else if self.lower_ns < 0 || self.upper_ns > limit.get() as i128 {
            Verdict::Blocked
        } else {
            Verdict::Pass
        }
    }
}

pub fn validate_stamp(stamp: &Stamp, clocks: &[Clock]) -> Result<()> {
    let clock = clocks
        .iter()
        .find(|clock| clock.id == stamp.clock_id)
        .ok_or(Error::Invalid("unknown clock"))?;
    if stamp.uncertainty_ns < clock.alignment_error_ns || stamp.uncertainty_ns < clock.resolution_ns
    {
        return Err(Error::Invalid("clock uncertainty"));
    }
    Ok(())
}

pub fn sample_latency(start: &Stamp, end: &Stamp, clocks: &[Clock]) -> Result<Elapsed> {
    validate_stamp(start, clocks)?;
    validate_stamp(end, clocks)?;
    if let (true, Some(a), Some(b)) = (start.clock_id == end.clock_id, start.mono_ns, end.mono_ns) {
        let elapsed = b.get() as i128 - a.get() as i128;
        return Ok(Elapsed {
            lower_ns: elapsed,
            upper_ns: elapsed,
        });
    }
    let elapsed = end.utc.unix_ns() - start.utc.unix_ns();
    let uncertainty = start.uncertainty_ns.get() as i128 + end.uncertainty_ns.get() as i128;
    Ok(Elapsed {
        lower_ns: elapsed - uncertainty,
        upper_ns: elapsed + uncertainty,
    })
}

/// A sanitized proof-to-commit or same-transaction observation issued by an
/// independent authority. The authorized intake pins the complete proof bytes.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct CausalScope {
    pub candidate_commit: Commit,
    pub run_id: Id,
    pub manifest_sha256: Sha,
    pub case_id: Id,
    pub sample_id: Id,
    pub subject_ref: Id,
    pub operation_ref: Id,
    pub generation: UInt,
    pub fence: UInt,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct CausalReceipt {
    pub scope: CausalScope,
    pub predecessor: Artifact,
    pub successor: Artifact,
    pub source: Source,
    pub source_ref: Id,
    pub at: Stamp,
}

#[derive(Clone, Debug)]
pub struct VerifiedCausalProof(CausalReceipt);

impl VerifiedCausalProof {
    pub fn read(
        root: &std::path::Path,
        artifact: &Artifact,
        scope: &CausalScope,
        clocks: &[Clock],
    ) -> Result<Self> {
        let path = super::artifact_path(root, artifact)?;
        let bytes = crate::config::bounded_read(&path, 1024 * 1024)?;
        if super::digest(&bytes) != artifact.sha256 {
            return Err(Error::Invalid("causal receipt digest"));
        }
        let receipt: CausalReceipt = super::decode(&bytes)?;
        if &receipt.scope != scope
            || receipt.predecessor == receipt.successor
            || receipt.predecessor == *artifact
            || receipt.successor == *artifact
            || !matches!(
                receipt.source,
                Source::MongoMajority | Source::Runtime | Source::K8sOperator
            )
        {
            return Err(Error::Invalid("causal receipt scope"));
        }
        validate_stamp(&receipt.at, clocks)?;
        let clock = clocks
            .iter()
            .find(|clock| clock.id == receipt.at.clock_id)
            .ok_or(Error::Invalid("causal source clock"))?;
        if clock.source != receipt.source || clock.incarnation_ref != receipt.source_ref {
            return Err(Error::Invalid("causal source identity"));
        }
        super::verify_artifact(root, &receipt.predecessor)?;
        super::verify_artifact(root, &receipt.successor)?;
        Ok(Self(receipt))
    }

    pub fn proves(&self, scope: &CausalScope, predecessor: &Event, successor: &Event) -> bool {
        &self.0.scope == scope
            && self.0.predecessor == predecessor.witness.artifact
            && self.0.successor == successor.witness.artifact
    }
}

pub fn causal_order(
    predecessor: &Event,
    successor: &Event,
    clocks: &[Clock],
    scope: &CausalScope,
    proof: Option<&VerifiedCausalProof>,
) -> Verdict {
    let Ok(bounds) = sample_latency(&predecessor.at, &successor.at, clocks) else {
        return Verdict::Blocked;
    };
    let time = bounds.strictly_ordered();
    if proof.is_some_and(|proof| !proof.proves(scope, predecessor, successor)) {
        return Verdict::Fail;
    }
    if time == Verdict::Blocked && proof.is_some() {
        return Verdict::Pass;
    }
    time
}

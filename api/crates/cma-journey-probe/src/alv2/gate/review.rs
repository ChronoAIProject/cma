use crate::alv2::{
    evidence::{artifact_path, decode, verify_artifact, Error},
    types::{Artifact, Commit, FileDigest, Id, Lane, Report, SchemaVersion, Sha, Utc, Verdict},
};
use serde::Deserialize;
use std::{collections::BTreeSet, io, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    schema_version: SchemaVersion,
    run_id: Id,
    lane: Lane,
    candidate_commit: Commit,
    manifest_sha256: Sha,
    review_payload_sha256: Sha,
    input_digests: Vec<FileDigest>,
    approvals: Vec<Decision>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(test, derive(serde::Serialize))]
pub(super) enum Role {
    #[serde(rename = "CMA Local K8s Manager")]
    LocalOperator,
    #[serde(rename = "Staging Operator")]
    StagingOperator,
    #[serde(rename = "CMA Principal Engineer")]
    PrincipalEngineer,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[cfg_attr(test, derive(serde::Serialize))]
enum Choice {
    #[serde(rename = "APPROVE")]
    Approve,
    #[serde(rename = "REJECT")]
    Reject,
    #[serde(rename = "PENDING")]
    Pending,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Decision {
    pub role: Role,
    pub identity_ref: Id,
    decision: Choice,
    pub signed_utc: Utc,
    approval_ref: Artifact,
    pub review_payload_sha256: Sha,
}

#[cfg(test)]
impl Decision {
    pub(super) fn fixture_signature_payload(&self) -> Vec<u8> {
        serde_json::to_vec(&(
            self.role,
            &self.identity_ref,
            self.decision,
            &self.signed_utc,
            &self.review_payload_sha256,
        ))
        .unwrap()
    }
}

pub(super) fn verify(
    directory: &Path,
    report: &Report,
    authenticate: impl Fn(&Decision, &[u8]) -> Verdict,
) -> Verdict {
    let Ok(directory) = directory.canonicalize() else {
        return Verdict::Blocked;
    };
    let path = match super::checksums::bundle_file(&directory, "review-approvals.json") {
        Ok(path) => path,
        Err(super::checksums::Error::Io(_)) => return Verdict::Blocked,
        Err(_) => return Verdict::Fail,
    };
    let bytes = match crate::config::bounded_read(&path, 1024 * 1024) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::InvalidData => return Verdict::Fail,
        Err(_) => return Verdict::Blocked,
    };
    let review: Review = match decode(&bytes) {
        Ok(review) => review,
        Err(_) => return Verdict::Fail,
    };
    if review.schema_version != report.schema_version
        || review.run_id != report.run_id
        || review.lane != report.lane
        || review.candidate_commit != report.candidate_commit
        || review.manifest_sha256 != report.manifest_sha256
        || review.review_payload_sha256 != report.review_payload_sha256
        || review.input_digests != report.input_digests
    {
        return Verdict::Fail;
    }

    let operator = match report.lane {
        Lane::LocalCmaV2 => Role::LocalOperator,
        Lane::Staging => Role::StagingOperator,
    };
    let mut roles = BTreeSet::new();
    let mut verdicts = Vec::new();
    for decision in &review.approvals {
        if decision.review_payload_sha256 != report.review_payload_sha256
            || !matches!(decision.role, Role::PrincipalEngineer) && decision.role != operator
            || !roles.insert(decision.role)
        {
            return Verdict::Fail;
        }
        let verified = verify_artifact(&directory, &decision.approval_ref)
            .and_then(|_| artifact_path(&directory, &decision.approval_ref))
            .and_then(|path| crate::config::bounded_read(&path, 1024 * 1024).map_err(Into::into));
        let bytes = match verified {
            Ok(bytes) => bytes,
            Err(Error::Invalid(_) | Error::JsonLine { .. }) => return Verdict::Fail,
            Err(Error::Io(_)) => {
                verdicts.push(Verdict::Blocked);
                continue;
            }
        };
        if crate::alv2::evidence::digest(&bytes) != decision.approval_ref.sha256 {
            return Verdict::Fail;
        }
        let verdict = match authenticate(decision, &bytes) {
            Verdict::Pass => match decision.decision {
                Choice::Approve => Verdict::Pass,
                Choice::Reject => Verdict::Fail,
                Choice::Pending => Verdict::Blocked,
            },
            unauthenticated => unauthenticated,
        };
        verdicts.push(verdict);
    }
    if roles.len() < 2 {
        verdicts.push(Verdict::Blocked);
    }
    crate::alv2::reconcile::combine(verdicts)
}

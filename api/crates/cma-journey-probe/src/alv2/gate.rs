use std::{io, path::Path};

mod canonical;
mod case_report;
mod catalog;
mod checksums;
mod coverage;
mod execute;
mod global_evidence;
mod human_report;
#[cfg(test)]
mod lease_alignment;
mod redlines;
mod report;
mod review;
mod timing;
#[cfg(test)]
mod validator_fixtures;
pub(super) use execute::execute;
#[cfg(test)]
mod tests;

pub(super) use catalog::{row, Row};

pub(super) enum Scope {
    All,
    Row(&'static Row),
}

pub(super) fn plan(lane: &Path, scope: &Scope, evidence: &Path) -> Result<(), &'static str> {
    if !lane.is_file() || evidence.as_os_str().is_empty() {
        return Err("qualification requires a lane file and evidence directory");
    }
    if evidence.exists() && !evidence.is_dir() {
        return Err("qualification evidence path must be a directory");
    }
    let rows = match scope {
        Scope::All => catalog::ROWS.as_slice(),
        Scope::Row(row) => std::slice::from_ref(row),
    };
    if !rows.iter().all(|row| row.valid()) {
        return Err("invalid qualification catalog");
    }
    tracing::info!(
        rows = rows.len(),
        minimum_cases = rows.iter().map(|row| row.minimum_cases()).sum::<usize>(),
        "computed qualification coverage"
    );
    Ok(())
}

pub(super) fn verify(directory: &Path) -> Result<(), &'static str> {
    match checksums::verify(directory) {
        Ok(inputs) => verify_frozen_bundle(directory, &inputs),
        Err(checksums::Error::Malformed) => Err("qualification evidence checksum index is invalid"),
        Err(checksums::Error::DigestMismatch) => Err("qualification evidence checksum mismatch"),
        Err(checksums::Error::Io(io::ErrorKind::NotFound)) => {
            Err("qualification evidence bundle is incomplete")
        }
        Err(checksums::Error::Io(_)) => Err("cannot read qualification evidence bundle"),
    }
}

fn verify_frozen_bundle(
    directory: &Path,
    inputs: &checksums::FrozenInputs,
) -> Result<(), &'static str> {
    use crate::alv2::{
        evidence::{Error, EvidenceBundle},
        types::Verdict,
    };
    let verified = (|| {
        let bundle = EvidenceBundle::read(directory)?;
        if !inputs.matches(&bundle.input_digests) {
            return Err(Error::Invalid(
                "qualification inputs changed during verification",
            ));
        }
        let report = report::compute(directory, &bundle)?;
        report::write(directory, &report, &bundle.manifest, inputs)?;
        let review = review::verify(directory, &report, |decision, _| {
            tracing::debug!(
                role = ?decision.role,
                reviewer = %decision.identity_ref.as_str(),
                signed_at = %decision.signed_utc.as_str(),
                review_payload = %decision.review_payload_sha256.as_str(),
                "approval awaits independent authority verification"
            );
            Verdict::Blocked
        });
        Ok::<_, Error>(crate::alv2::reconcile::combine([
            report.global_verdict,
            review,
        ]))
    })();
    match verified {
        Ok(Verdict::Pass) => Ok(()),
        Ok(Verdict::Fail) => Err("qualification evidence failed verification"),
        Ok(Verdict::Blocked) | Err(Error::Io(io::ErrorKind::NotFound)) => {
            Err("qualification evidence is incomplete")
        }
        Err(Error::Invalid("unknown clock")) => {
            tracing::error!("qualification evidence is missing a clock descriptor");
            Err("qualification evidence is incomplete")
        }
        Err(error) => {
            tracing::error!(reason = %error, "qualification verification could not read frozen evidence");
            Err("qualification evidence could not be verified")
        }
    }
}

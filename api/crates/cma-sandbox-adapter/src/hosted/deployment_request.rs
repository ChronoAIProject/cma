//! Recover the exact historical provider request and construct the admitted successor.
use crate::provider_model::ProviderSandboxRequest;
use cma_runtime_wire::provider_finality::provider_request_digest;
use cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION;
use super::retained_deployment_policy::{historical_policy_order, retained_predecessor_selection, retained_successor_admission, retained_successor_fields, RetainedPredecessorFacts, RetainedPredecessorFacts::*, RetainedPredecessorPlan::*};
use super::deployment::{
    image_sha256, provider_request_fingerprint, provider_request_identity, validate_runtime_image,
    DeploymentError, RUNTIME_CONTRACT_METADATA, RUNTIME_GENERATION_METADATA,
    RUNTIME_IMAGE_METADATA, SPEC_FINGERPRINT_METADATA,
};

pub const JOURNAL_RECOVERY: &str = "CHRONO_RUNTIME_LEGACY_JOURNAL_RECOVERY_ENABLED";
const RUNTIME_GENERATION: &str = "CHRONO_RUNTIME_GENERATION";
const RUNTIME_CONTRACT: &str = "CHRONO_RUNTIME_CONTRACT";
const HISTORICAL_RUNTIME_CONTRACT: &str = "3";

// formal: core — Prefer the eligible current request and test each original historical policy in exact order, stopping at the first matching digest. | hosted::retained_deployment_policy::retained_predecessor_selection
pub fn retained_predecessor_for_digest(
        request: &ProviderSandboxRequest,
        recorded_contract: Option<&str>,
        digest: &str,
    ) -> Result<ProviderSandboxRequest, DeploymentError> {
        let identity = provider_request_identity(request)?;
        let decide = |facts: RetainedPredecessorFacts<'_>| retained_predecessor_selection(
            recorded_contract, &identity.runtime_contract, RUNTIME_CONTRACT_VERSION, digest, facts,
        );
        let initial = decide(Current(None));
        let route = if initial == ReadCurrentDigest {
            let actual_digest = provider_request_digest(request)?;
            decide(Current(Some(&actual_digest)))
        } else {
            initial
        };
        if route == ReturnCurrent {
            return Ok(request.clone());
        }

        if route == BeginHistory {
            let mut historical = request.clone();
            historical.metadata.insert(
                RUNTIME_CONTRACT_METADATA.into(),
                HISTORICAL_RUNTIME_CONTRACT.into(),
            );
            historical
                .env
                .insert(RUNTIME_CONTRACT.into(), HISTORICAL_RUNTIME_CONTRACT.into());
            for (index, policy) in historical_policy_order().into_iter().enumerate() {
                match policy {
                    Some(policy) => historical
                        .env
                        .insert(JOURNAL_RECOVERY.into(), policy.into()),
                    None => historical.env.remove(JOURNAL_RECOVERY),
                };
                historical.metadata.remove(SPEC_FINGERPRINT_METADATA);
                let fingerprint = provider_request_fingerprint(&historical)?;
                historical
                    .metadata
                    .insert(SPEC_FINGERPRINT_METADATA.into(), fingerprint);
                let observed = provider_request_digest(&historical)?;
                match decide(Historical { index, digest: &observed }) {
                    ReturnHistorical => return Ok(historical),
                    ContinueHistory => {},
                    Refuse => break,
                    _ => unreachable!("the historical digest has been observed"),
                }
            }
        }
        Err(DeploymentError::Rejected(
            "retained startup policy predecessor differs from its recorded request".into(),
        ))
    }

// formal: core — Correlate the exact Home, successor generation and frozen fingerprint before updating the original metadata and runtime environment. | hosted::retained_deployment_policy::retained_successor_admission
pub fn retained_startup_policy_successor(
        request: &ProviderSandboxRequest,
        image: &str,
        generation: u64,
    ) -> Result<ProviderSandboxRequest, DeploymentError> {
        validate_runtime_image(&request.image.uri)?;
        validate_runtime_image(image)?;
        use super::retained_deployment_policy::RetainedSuccessorPlan::*;
        let predecessor = provider_request_identity(request)?;
        let home = request.metadata.get("cma/home-identity").map(String::as_str);
        let environment_generation = request.env.get(RUNTIME_GENERATION).map(String::as_str);
        let metadata_generation = request.metadata.get(RUNTIME_GENERATION_METADATA).map(String::as_str);
        let decide = |observed: Option<&str>| retained_successor_admission(
            predecessor.generation, generation, request.volumes.len(), home,
            environment_generation, metadata_generation, &predecessor.spec_fingerprint, observed,
        );
        if decide(None) == RefuseGenerationOrHome {
            return Err(DeploymentError::Rejected(
                "retained startup policy requires an exact home and a reserved successor generation".into(),
            ));
        }
        let mut successor = request.clone();
        successor.metadata.remove(SPEC_FINGERPRINT_METADATA);
        let fingerprint = provider_request_fingerprint(&successor)?;
        if decide(Some(&fingerprint)) != Render {
            return Err(DeploymentError::Rejected(
                "frozen retained runtime fingerprint does not match".into(),
            ));
        }

        let generation = generation.to_string();
        let image_identity = image_sha256(image);
        let fields = retained_successor_fields(image, &image_identity, &generation, RUNTIME_CONTRACT_VERSION);
        successor.image.uri = fields.image_uri.to_owned();
        successor.metadata.insert(RUNTIME_GENERATION_METADATA.into(), fields.generation.to_owned());
        successor.metadata.insert(RUNTIME_IMAGE_METADATA.into(), fields.image_identity.to_owned());
        successor.metadata.insert(RUNTIME_CONTRACT_METADATA.into(), fields.contract.to_owned());
        let contract = fields.contract.to_owned();
        successor.env.insert(RUNTIME_GENERATION.into(), generation);
        successor.env.insert(RUNTIME_CONTRACT.into(), contract);
        successor.env.remove(JOURNAL_RECOVERY);
        successor.metadata.insert(
            SPEC_FINGERPRINT_METADATA.into(),
            provider_request_fingerprint(&successor)?,
        );
        Ok(successor)
    }

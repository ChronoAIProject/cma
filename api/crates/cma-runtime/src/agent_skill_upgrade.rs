//! Replace exactly one proved installation; the published directory is never absent.
use crate::{
    agent_skill_install::{file_fault, require_live_target, root, Stage, MARKER},
    config::RuntimeConfig,
    failure::{Result, RuntimeError},
};
use cma_runtime::skill_destination::{stage_absent, stage_root_ready};
use cma_runtime::skill_exchange::{
    allow_comparison_cleanup, exchange_identity, failed_stage_cleanup, journal_conflict,
    retry_exhausted, sync_evidence_parent,
};
use cma_runtime::skill_preparation::tree_evidence;
use cma_runtime::skill_publication::{
    discard_previous, previous_unavailable, proof_optional, replay_authorized, reservation_needed,
    retry_budget, terminal_evidence,
};
use cma_runtime_wire::agent_skill_install::{AgentSkillInstallReceipt, AgentSkillInstallRequest};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    path::{Path, PathBuf},
};

#[path = "agent_skill_upgrade_cleanup.rs"]
mod cleanup;
#[path = "agent_skill_upgrade_predecessor.rs"]
mod predecessor;
#[path = "agent_skill_upgrade_preparation.rs"]
pub(crate) mod preparation;
#[path = "agent_skill_upgrade_retention.rs"]
mod retention;
#[cfg(test)]
#[path = "agent_skill_upgrade_tests.rs"]
mod tests;
#[cfg(test)]
use tests::point;
#[path = "agent_skill_upgrade_tree.rs"]
pub(super) mod tree;
use predecessor::load_proof;
use preparation::DirectoryIdentity;
pub(crate) use tree::{exchange_entries, install_staged_archive};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {
    request_sha256: String,
    previous_tree: String,
    new_tree: String,
    // Earlier proof writers retained every tree. Missing policy must never permit deletion.
    #[serde(default = "retain_previous")]
    retain_previous: bool,
    #[serde(default)]
    comparison_tree: Option<String>,
    #[serde(default)]
    previous_directory: Option<DirectoryIdentity>,
    #[serde(default)]
    comparison_directory: Option<DirectoryIdentity>,
    #[serde(default)]
    candidate_directory: Option<DirectoryIdentity>,
}
fn retain_previous() -> bool {
    true
}
fn recovery_conflict() -> RuntimeError {
    let reason = cma_runtime_wire::agent_skill_install::AgentSkillUpgradeRefusal::RecoveryConflict;
    RuntimeError::rejected(reason.code(), reason.to_string())
}

pub(crate) fn conflict(detail: &str) -> RuntimeError {
    RuntimeError::rejected("agent_skill_upgrade_conflict", detail)
}
fn io(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable(
        "agent_skill_upgrade_unavailable",
        format!("skill replacement: {error}"),
    )
}
fn staging(parent: &Path, request: &AgentSkillInstallRequest) -> PathBuf {
    parent
        .parent()
        .expect("skills has a home")
        .join(".cma-skill-upgrades")
        .join(&request.request_sha256)
}
// formal: core — Validate state and proof directories and sync only a newly created evidence parent. | skill_exchange::sync_evidence_parent
fn proof_path(config: &RuntimeConfig, request: &AgentSkillInstallRequest) -> Result<PathBuf> {
    let parent = config.state_root.join("skill-upgrades");
    if !crate::paths::path_is_directory(&config.state_root) {
        return Err(conflict("runtime state is not a directory"));
    }
    let creation = std::fs::create_dir(&parent);
    let failure = creation.as_ref().err().map(file_fault);
    if !stage_root_ready(failure) {
        creation.map_err(io)?;
    }
    if sync_evidence_parent(failure) {
        crate::fs_durability::sync_parent(&parent).map_err(io)?;
    }
    if !crate::paths::path_is_directory(&parent) {
        return Err(conflict("upgrade evidence parent is not a directory"));
    }
    Ok(parent.join(format!("{}.json", request.request_sha256)))
}
// formal: core — Publish encoded proof through exclusive creation of a checked private record. | skill_destination::pending_record
fn publish_proof(path: &Path, proof: &Proof) -> Result<()> {
    crate::agent_skill_install::publish_record(
        path,
        &serde_json::to_vec(proof).expect("serializable proof"),
    )
}
pub(crate) fn preflight(config: &RuntimeConfig, request: &AgentSkillInstallRequest) -> Result<()> {
    let parent = root(config, request)?;
    if !crate::paths::path_is_directory(&parent.join(&request.skill.id)) {
        return Err(conflict(
            "previous skill destination is not a real directory",
        ));
    }
    Ok(())
}

#[cfg(test)]
async fn install(
    config: &RuntimeConfig,
    client: &reqwest::Client,
    request: &AgentSkillInstallRequest,
) -> Result<AgentSkillInstallReceipt> {
    install_guarded(config, client, request, &|| Ok(())).await
}

// formal: core — Observe the journal only for the terminal replacement outcome selected by the publication rule. | skill_publication::terminal_evidence
pub(crate) async fn install_guarded(
    config: &RuntimeConfig,
    client: &reqwest::Client,
    request: &AgentSkillInstallRequest,
    check: &(impl Fn() -> Result<()> + Sync),
) -> Result<AgentSkillInstallReceipt> {
    crate::agent_skill_install::validate(request)?;
    let result = replace(config, client, request, check).await;
    let evidence = config
        .state_root
        .join("skill-upgrades")
        .join(format!("{}.json", request.request_sha256));
    let retryable = result.as_ref().err().map(|error| error.retryable);
    let observation = terminal_evidence(retryable)
        .then(|| std::fs::symlink_metadata(&evidence).map(|_| ()).map_err(|_| ()));
    if journal_conflict(retryable, observation) {
        return Err(recovery_conflict());
    }
    result
}

async fn replace(
    config: &RuntimeConfig,
    client: &reqwest::Client,
    request: &AgentSkillInstallRequest,
    check: &(impl Fn() -> Result<()> + Sync),
) -> Result<AgentSkillInstallReceipt> {
    let upgrade = request
        .upgrade
        .as_ref()
        .ok_or_else(|| conflict("upgrade intent is absent"))?;
    let parent = root(config, request)?;
    let target = parent.join(&request.skill.id);
    let skills = tree::directory(&parent)?;
    let default_stage = staging(&parent, request);
    let stage_parent = default_stage.parent().expect("upgrade stage parent");
    let reservation_path = Stage::evidence(config, request);
    let evidence = config
        .state_root
        .join("skill-upgrades")
        .join(format!("{}.json", request.request_sha256));
    let receipt = AgentSkillInstallReceipt::from_request(request);
    // Replay correlates the receipt with the exact published directory and
    // confirms an interrupted exchange before handling retained staging.
    let installed = tree::child_directory(&skills, &request.skill.id)
        .map_err(|_| conflict("previous skill destination is not a real directory"))?;
    let receipt_matches = tree::matches_receipt(
        tree::read_receipt(&installed).ok().flatten().as_ref(),
        &receipt,
    );
    let proof = load_proof(&evidence, request);
    let predecessor = predecessor::recover(
        (config, client),
        request,
        (&parent, &skills, &installed),
        (&default_stage, &evidence),
        (&proof, receipt_matches.then_some(&receipt)),
        check,
    )
    .await?;
    if receipt_matches {
        let (published, pending_exchange) =
            Stage::verify_publication(&config.home, &reservation_path, &skills, &installed)
                .map_err(|_| recovery_conflict())?;
        let proof = match proof {
            Ok(proof) => proof,
            Err(error) if proof_optional(
                published,
                pending_exchange.map(|DirectoryIdentity(device, inode)| (device, inode)),
            ) => {
                // A confirmed exchange authorizes the receipt. Damaged cleanup
                // evidence leaves the displaced and comparison trees retained.
                tracing::warn!(code = %error.code, "published skill cleanup proof unreadable");
                None
            }
            Err(_) => return Err(recovery_conflict()),
        };
        if !replay_authorized(published, predecessor) {
            return Err(recovery_conflict());
        }
        let recorded = proof.as_ref().and_then(|proof| proof.candidate_directory);
        if !observed_identity(&config.home, recorded, &installed)? {
            return Err(recovery_conflict());
        }
        let stage = Stage::read(
            config,
            &reservation_path,
            stage_parent,
            &request.request_sha256,
        )
        .map_err(|_| recovery_conflict())?;
        check()?;
        if let Some(expected) = pending_exchange {
            let staged = match &stage {
                Some(stage) => stage.open(),
                None => tree::directory(&default_stage),
            }
            .map_err(|_| recovery_conflict())?;
            let displaced =
                tree::child_directory(&staged, "new").map_err(|_| recovery_conflict())?;
            if !expected.matches(&config.home, &displaced)? {
                return Err(recovery_conflict());
            }
            require_live_target(&parent, &skills, &request.skill.id, &installed)
                .map_err(|_| recovery_conflict())?;
            Stage::confirm_exchange(
                &config.home,
                &reservation_path,
                &skills,
                &installed,
                &displaced,
            )?;
        }
        return finish_published(
            config,
            request,
            (&parent, &skills, &installed),
            stage.as_ref(),
            proof.as_ref(),
            receipt,
        );
    }
    let evidence = proof_path(config, request)?;
    let reservation = Stage::read(
        config,
        &reservation_path,
        stage_parent,
        &request.request_sha256,
    )?;
    let (proof, reservation) = match proof.map_err(|_| recovery_conflict())? {
        Some(proof) => {
            if let Some(stage) = &reservation {
                stage.require_current().map_err(|_| recovery_conflict())?;
            }
            if !reservation_needed(proof.comparison_tree.as_deref(), reservation.is_some()) {
                return Err(recovery_conflict());
            }
            (proof, reservation)
        }
        None => {
            check()?;
            preflight(config, request)?;
            if let Some(stage) = reservation {
                stage.clean(&reservation_path)?;
            }
            retention::prepare(&default_stage)?;
            let stage = Stage::reserve(
                config,
                &reservation_path,
                stage_parent,
                &request.request_sha256,
            )?;
            if let Err(error) = preparation::begin(&evidence, request) {
                let _ = stage.clean(&reservation_path);
                return Err(error);
            }
            let result =
                prepare(config, client, request, (&target, &evidence), &stage, check).await;
            let failure = result.as_ref().err().map(|error| error.retryable);
            let observation = failure.and_then(|_| {
                std::fs::symlink_metadata(&evidence).err().as_ref().map(file_fault)
            });
            if failed_stage_cleanup(failure, observation) {
                let _ = stage.clean(&reservation_path);
            }
            (result?, Some(stage))
        }
    };
    let stage = reservation
        .as_ref()
        .map_or(default_stage.as_path(), |stage| &stage.path);
    let staged = match &reservation {
        Some(stage) => stage.open(),
        None => tree::directory(stage),
    }
    .map_err(|_| recovery_conflict())?;
    let candidate = tree::child_directory(&staged, "new").map_err(|_| recovery_conflict())?;
    // Without this request's receipt, only the two proved trees permit exchange.
    // Every other observed state fails terminally with the previous version;
    // preserve all staged, installed and journal evidence for owner action.
    if !observed_identity(&config.home, proof.previous_directory, &installed).unwrap_or(false)
        || !observed_identity(&config.home, proof.candidate_directory, &candidate).unwrap_or(false)
        || !tree_evidence(
            tree::digest_open(&installed, upgrade.previous_receipt.as_ref()).ok().as_deref(),
            &proof.previous_tree,
        )
        || !tree_evidence(
            tree::digest_open(&candidate, Some(&receipt)).ok().as_deref(),
            &proof.new_tree,
        )
    {
        return Err(recovery_conflict());
    }
    crate::fs_durability::sync_file(&evidence).map_err(|_| recovery_conflict())?;
    crate::fs_durability::sync_parent(&evidence).map_err(|_| recovery_conflict())?;
    root(config, request).map_err(|_| recovery_conflict())?;
    check()?;
    require_live_target(&parent, &skills, &request.skill.id, &installed)
        .map_err(|_| recovery_conflict())?;
    if let Some(reservation) = &reservation {
        reservation
            .require_current()
            .map_err(|_| recovery_conflict())?;
    }
    Stage::record_publication(
        &config.home,
        &reservation_path,
        &skills,
        &candidate,
        Some(&installed),
    )?;
    tree::exchange(&skills, &staged, &request.skill.id, &installed, &candidate)
        .map_err(|_| recovery_conflict())?;
    if let Some(reservation) = &reservation {
        reservation
            .require_current()
            .map_err(|_| recovery_conflict())?;
        tree::require_child(&reservation.open()?, "new", &installed)
            .map_err(|_| recovery_conflict())?;
    } else {
        tree::require_child(&tree::directory(stage)?, "new", &installed)
            .map_err(|_| recovery_conflict())?;
    }
    require_live_target(&parent, &skills, &request.skill.id, &candidate)
        .map_err(|_| recovery_conflict())?;
    Stage::confirm_exchange(
        &config.home,
        &reservation_path,
        &skills,
        &candidate,
        &installed,
    )?;
    point(config, "exchanged")?;
    finish_published(
        config,
        request,
        (&parent, &skills, &candidate),
        reservation.as_ref(),
        Some(&proof),
        receipt,
    )
}

// formal: core — Observe a held directory only for a recorded identity and keep a metadata failure distinct from mismatch. | skill_exchange::exchange_identity
fn observed_identity(
    home: &Path,
    saved: Option<DirectoryIdentity>,
    directory: &File,
) -> Result<bool> {
    let current = saved
        .map(|_| DirectoryIdentity::on_volume(home, directory))
        .transpose()?;
    let fields = |DirectoryIdentity(device, inode)| (device, inode);
    Ok(exchange_identity(saved.map(fields), current.map(fields)))
}

// This function cannot exchange directories. Its terminal budget therefore cannot
// misclassify a published target, even if the proof file is subsequently lost.
async fn prepare(
    config: &RuntimeConfig,
    client: &reqwest::Client,
    request: &AgentSkillInstallRequest,
    paths: (&Path, &Path),
    reservation: &Stage,
    check: &(impl Fn() -> Result<()> + Sync),
) -> Result<Proof> {
    let (target, evidence) = paths;
    let stage = &reservation.path;
    let result: Result<Proof> = async {
        let upgrade = request.upgrade.as_ref().expect("upgrade intent checked");
        let receipt = AgentSkillInstallReceipt::from_request(request);
        let comparison = install_staged_archive(config, client, &upgrade.previous, reservation, "previous", check)
            .await.map_err(|error| {
                if previous_unavailable(&error.code) {
                    RuntimeError::rejected("agent_skill_upgrade_previous_unavailable",
                        "Previous archive is absent from the warm cache and cannot be fetched; restore access to that exact version or its checksum-verified cache before a new attempt.")
                } else { error }
            })?;
        reservation.require_current()?;
        point(config, "previous_extracted")?;
        // A profile installation has no marker. Live installations must carry
        // the exact previous receipt; a marker alone never proves its files.
        let installed = tree::directory(target)?;
        let previous_directory = DirectoryIdentity::on_volume(&config.home, &installed)?;
        let (previous, comparison_tree) =
            tree::prove_previous(&comparison, &installed, upgrade.previous_receipt.as_ref())?;
        if previous.has_extra {
            retention::reserve(stage, previous.bytes)?;
        }
        let previous_tree = previous.digest();
        let extracted = install_staged_archive(config, client, &request.skill, reservation, "new", check).await?;
        reservation.require_current()?;
        point(config, "new_extracted")?;
        let new_tree = tree::digest_open(&extracted, None)?;
        crate::agent_skill_install::write_receipt(&extracted, &receipt)?;
        point(config, "receipt_staged")?;
        let proof = Proof {
            request_sha256: request.request_sha256.clone(),
            previous_tree,
            new_tree,
            retain_previous: previous.has_extra,
            comparison_tree: Some(comparison_tree),
            previous_directory: Some(previous_directory),
            comparison_directory: Some(DirectoryIdentity::on_volume(&config.home, &comparison)?),
            candidate_directory: Some(DirectoryIdentity::on_volume(&config.home, &extracted)?),
        };
        publish_proof(evidence, &proof)?;
        point(config, "proof_published")?;
        Ok(proof)
    }.await;
    let before_proof = std::fs::symlink_metadata(evidence)
        .is_err_and(|error| stage_absent(file_fault(&error)));
    let retryable = result.as_ref().err().map(|error| error.retryable);
    let journal = if retry_budget(before_proof, retryable) {
        Some(preparation::attempt_budget(evidence, request)?)
    } else {
        None
    };
    if retry_exhausted(before_proof, retryable, journal) {
        Err(preparation::refusal())
    } else {
        result
    }
}

// formal: core — Recheck the held target and complete receipt after best-effort stage cleanup. | skill_publication::published_receipt
fn finish_published(
    config: &RuntimeConfig,
    request: &AgentSkillInstallRequest,
    publication: (&Path, &File, &File),
    reservation: Option<&Stage>,
    proof: Option<&Proof>,
    receipt: AgentSkillInstallReceipt,
) -> Result<AgentSkillInstallReceipt> {
    let (parent, skills, target) = publication;
    require_live_target(parent, skills, &request.skill.id, target)
        .map_err(|_| recovery_conflict())?;
    skills.sync_all().map_err(io)?;
    if let Some(stage) = reservation {
        if let Ok(directory) = stage.open() {
            directory.sync_all().map_err(io)?;
        }
    }
    point(config, "exchange_synced")?;
    // Cleanup is optional after publication. A changed/missing tree, or a cleanup
    // error, cannot undo the correlated receipt or keep conversation input blocked.
    if let Some(reservation) = reservation {
        if let Err(error) = clean_published(config, request, reservation, proof) {
            tracing::warn!(request_sha256 = %request.request_sha256, code = %error.code,
                "published skill upgrade retained staging pending cleanup");
        }
    }
    point(config, "previous_retained")?;
    Stage::finish_search(&Stage::evidence(config, request))?;
    if !tree::matches_receipt(tree::read_receipt(target)?.as_ref(), &receipt) {
        return Err(recovery_conflict());
    }
    require_live_target(parent, skills, &request.skill.id, target)
        .map_err(|_| recovery_conflict())?;
    Ok(receipt)
}

// formal: core — Release entries only with the held identities and corresponding retained evidence. | skill_exchange::allow_comparison_cleanup
fn clean_published(
    config: &RuntimeConfig,
    request: &AgentSkillInstallRequest,
    reservation: &Stage,
    proof: Option<&Proof>,
) -> Result<()> {
    reservation.clean_extraction()?;
    if let Some(proof) = proof {
        let previous_receipt = request
            .upgrade
            .as_ref()
            .and_then(|u| u.previous_receipt.as_ref());
        let previous = proof
            .previous_directory
            .map(|DirectoryIdentity(device, inode)| (device, inode));
        if let Some(identity) = proof
            .previous_directory
            .filter(|_| discard_previous(proof.retain_previous, previous))
        {
            reservation.clean_entry("new", identity, |directory| {
                tree_evidence(
                    tree::digest_open(directory, previous_receipt).ok().as_deref(),
                    &proof.previous_tree,
                )
            })?;
        }
        let comparison = proof
            .comparison_directory
            .map(|DirectoryIdentity(device, inode)| (device, inode));
        if allow_comparison_cleanup(comparison, proof.comparison_tree.as_deref()) {
            let identity = proof.comparison_directory.ok_or_else(recovery_conflict)?;
            let digest = proof.comparison_tree.as_ref().ok_or_else(recovery_conflict)?;
            reservation.clean_entry("previous", identity, |directory| {
                tree_evidence(tree::digest_open(directory, None).ok().as_deref(), digest)
            })?;
        }
        reservation.clean_empty(&Stage::evidence(config, request))?;
    }
    Ok(())
}

#[cfg(not(test))]
fn point(_config: &RuntimeConfig, _name: &str) -> Result<()> {
    Ok(())
}

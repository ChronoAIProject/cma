//! Replace exactly one proved installation; the published directory is never absent.
use crate::{
    agent_skill_install::{root, Stage, MARKER},
    config::RuntimeConfig,
    failure::{Result, RuntimeError},
};
use layer3_adapter::{AgentSkillInstallReceipt, AgentSkillInstallRequest};
use serde::{Deserialize, Serialize};
use std::{
    fs::OpenOptions,
    io::Write as _,
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
};

#[path = "agent_skill_upgrade_preparation.rs"]
mod preparation;
#[path = "agent_skill_upgrade_retention.rs"]
mod retention;
#[cfg(test)]
#[path = "agent_skill_upgrade_tests.rs"]
mod tests;
#[path = "agent_skill_upgrade_tree.rs"]
mod tree;
pub(crate) use tree::exchange_entries;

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
}
fn retain_previous() -> bool {
    true
}
fn recovery_conflict() -> RuntimeError {
    let reason = layer3_adapter::AgentSkillUpgradeRefusal::RecoveryConflict;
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
fn proof_path(config: &RuntimeConfig, request: &AgentSkillInstallRequest) -> Result<PathBuf> {
    let parent = config.state_root.join("skill-upgrades");
    if !crate::paths::path_is_directory(&config.state_root) {
        return Err(conflict("runtime state is not a directory"));
    }
    match std::fs::create_dir(&parent) {
        Ok(()) => crate::fs_durability::sync_parent(&parent).map_err(io)?,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(io(error)),
    }
    if !crate::paths::path_is_directory(&parent) {
        return Err(conflict("upgrade evidence parent is not a directory"));
    }
    Ok(parent.join(format!("{}.json", request.request_sha256)))
}
fn load_proof(path: &Path, request: &AgentSkillInstallRequest) -> Result<Option<Proof>> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io(error)),
        Ok(m) if m.is_file() && !m.is_symlink() && m.len() <= 4096 => {}
        _ => return Err(conflict("invalid upgrade evidence")),
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(io)?;
    let proof: Proof =
        serde_json::from_reader(file).map_err(|_| conflict("invalid upgrade evidence"))?;
    let digest = |v: &str| {
        v.len() == 64
            && v.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    if proof.request_sha256 != request.request_sha256
        || !digest(&proof.previous_tree)
        || !digest(&proof.new_tree)
        || proof
            .comparison_tree
            .as_ref()
            .is_some_and(|value| !digest(value))
    {
        return Err(conflict("upgrade evidence belongs to another request"));
    }
    Ok(Some(proof))
}
fn publish_proof(path: &Path, proof: &Proof) -> Result<()> {
    let temporary = path.with_extension("partial");
    match std::fs::symlink_metadata(&temporary) {
        Ok(m) if m.is_file() && !m.is_symlink() => std::fs::remove_file(&temporary).map_err(io)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Err(conflict("unexpected partial upgrade evidence")),
    }
    write_new(
        &temporary,
        &serde_json::to_vec(proof).expect("serializable proof"),
    )?;
    crate::agent_skill_install::rename_new(&temporary, path).map_err(io)?;
    crate::fs_durability::sync_parent(path).map_err(io)
}
fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(io)?;
    file.write_all(bytes).map_err(io)?;
    file.sync_all().map_err(io)
}
fn clean(path: &Path) -> Result<()> {
    let parent = path.parent().expect("staging has a parent");
    if std::fs::symlink_metadata(parent).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(());
    }
    tree::directory(parent)?;
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() && !m.is_symlink() => {
            crate::fs_durability::remove_dir_all(path).map_err(io)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io(error)),
        _ => Err(conflict("upgrade staging is not a real directory")),
    }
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
    if result.as_ref().is_err_and(|error| !error.retryable)
        && std::fs::symlink_metadata(&evidence).is_ok()
    {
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
    let default_stage = staging(&parent, request);
    let stage_parent = default_stage.parent().expect("upgrade stage parent");
    let reservation_path = Stage::evidence(config, request);
    let evidence = config
        .state_root
        .join("skill-upgrades")
        .join(format!("{}.json", request.request_sha256));
    let receipt = AgentSkillInstallReceipt::from_request(request);
    // The correlated receipt proves exchange even if files changed afterward or
    // the optional cleanup evidence is damaged. Never report the previous version.
    if tree::receipt_matches(&target, &receipt).unwrap_or(false) {
        let proof = load_proof(&evidence, request).ok().flatten();
        let stage = Stage::read(&reservation_path, stage_parent, &request.request_sha256)
            .ok()
            .flatten();
        check()?;
        return finish_published(
            config,
            request,
            &parent,
            stage.as_ref(),
            proof.as_ref(),
            receipt,
        );
    }
    let evidence = proof_path(config, request)?;
    let reservation = Stage::read(&reservation_path, stage_parent, &request.request_sha256)?;
    let (proof, reservation) = match load_proof(&evidence, request)
        .map_err(|_| recovery_conflict())?
    {
        Some(proof) => {
            if let Some(stage) = &reservation {
                stage.require_current()?;
            } else if proof.comparison_tree.is_some() {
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
            preparation::begin(&evidence, request)?;
            retention::prepare(&default_stage)?;
            let stage = Stage::reserve(&reservation_path, stage_parent, &request.request_sha256)?;
            let result =
                prepare(config, client, request, (&target, &evidence), &stage, check).await;
            if result.is_err()
                && std::fs::symlink_metadata(&evidence)
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            {
                let _ = stage.clean(&reservation_path);
            }
            (result?, Some(stage))
        }
    };
    let stage = reservation
        .as_ref()
        .map_or(default_stage.as_path(), |stage| &stage.path);
    let candidate = stage.join("new");
    // Without this request's receipt, only the two proved trees permit exchange.
    // Every other observed state fails terminally with the previous version;
    // preserve all staged, installed and journal evidence for owner action.
    if tree::digest(&target, upgrade.previous_receipt.as_ref())
        .ok()
        .as_deref()
        != Some(&proof.previous_tree)
        || tree::digest(&candidate, Some(&receipt)).ok().as_deref() != Some(&proof.new_tree)
    {
        return Err(recovery_conflict());
    }
    crate::fs_durability::sync_file(&evidence).map_err(|_| recovery_conflict())?;
    crate::fs_durability::sync_parent(&evidence).map_err(|_| recovery_conflict())?;
    root(config, request).map_err(|_| recovery_conflict())?;
    check()?;
    if let Some(reservation) = &reservation {
        reservation.require_current()?;
    }
    if tree::exchange(config, request, stage).is_err()
        && !tree::receipt_matches(&target, &receipt).unwrap_or(false)
    {
        return Err(recovery_conflict());
    }
    point(config, "exchanged")?;
    finish_published(
        config,
        request,
        &parent,
        reservation.as_ref(),
        Some(&proof),
        receipt,
    )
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
        let candidate = stage.join("new");
        let expected = stage.join("previous");
        crate::skills::install_prepared(config, client, &upgrade.previous, &expected)
            .await.map_err(|error| {
                if error.code == "skill_unavailable" {
                    RuntimeError::rejected("agent_skill_upgrade_previous_unavailable",
                        "Previous archive is absent from the warm cache and cannot be fetched; restore access to that exact version or its checksum-verified cache before a new attempt.")
                } else { error }
            })?;
        check()?;
        reservation.require_current()?;
        point(config, "previous_extracted")?;
        // A profile installation has no marker. Live installations must carry
        // the exact previous receipt; a marker alone never proves its files.
        if std::fs::symlink_metadata(expected.join(MARKER)).is_ok() {
            return Err(conflict("previous archive contains a reserved receipt"));
        }
        let previous =
            tree::prove_previous(&expected, target, upgrade.previous_receipt.as_ref())?;
        if previous.has_extra {
            retention::reserve(stage, previous.bytes)?;
        }
        let previous_tree = previous.digest();
        crate::skills::install_prepared(config, client, &request.skill, &candidate).await?;
        check()?;
        reservation.require_current()?;
        point(config, "new_extracted")?;
        let new_tree = tree::digest(&candidate, None)?;
        write_new(
            &candidate.join(MARKER),
            &serde_json::to_vec(&receipt).expect("serializable receipt"),
        )?;
        crate::fs_durability::sync_tree(stage).map_err(io)?;
        point(config, "receipt_staged")?;
        let proof = Proof {
            request_sha256: request.request_sha256.clone(),
            previous_tree,
            new_tree,
            retain_previous: previous.has_extra,
            comparison_tree: Some(tree::digest(&expected, None)?),
        };
        publish_proof(evidence, &proof)?;
        point(config, "proof_published")?;
        Ok(proof)
    }.await;
    let before_proof = std::fs::symlink_metadata(evidence)
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
    if before_proof
        && result.as_ref().is_err_and(|error| error.retryable)
        && preparation::exhausted(evidence, request)?
    {
        Err(preparation::refusal())
    } else {
        result
    }
}

fn finish_published(
    config: &RuntimeConfig,
    request: &AgentSkillInstallRequest,
    parent: &Path,
    reservation: Option<&Stage>,
    proof: Option<&Proof>,
    receipt: AgentSkillInstallReceipt,
) -> Result<AgentSkillInstallReceipt> {
    crate::fs_durability::sync_directory(parent).map_err(io)?;
    let reservation = reservation.filter(|stage| stage.require_current().is_ok());
    if let Some(stage) = reservation {
        crate::fs_durability::sync_directory(&stage.path).map_err(io)?;
    }
    point(config, "exchange_synced")?;
    // Cleanup is optional after publication. A changed/missing tree, or a cleanup
    // error, cannot undo the correlated receipt or keep conversation input blocked.
    if let (Some(proof), Some(reservation)) = (proof, reservation) {
        let stage = &reservation.path;
        let old = stage.join("new");
        let expected = stage.join("previous");
        let previous_receipt = request
            .upgrade
            .as_ref()
            .and_then(|u| u.previous_receipt.as_ref());
        if !proof.retain_previous
            && tree::digest(&old, previous_receipt).ok().as_deref() == Some(&proof.previous_tree)
        {
            if let Err(error) = clean(&old) {
                tracing::warn!(request_sha256 = %request.request_sha256, code = %error.code,
                    "published skill upgrade retained old data after cleanup failure");
            }
        }
        if proof.comparison_tree.is_some()
            && tree::digest(&expected, None).ok() == proof.comparison_tree
        {
            let _ = clean(&expected);
        }
        // Remove only an empty container; never recursively delete unexpected entries.
        if crate::fs_durability::remove_dir(stage).is_ok() {
            let _ = crate::fs_durability::remove_file(&Stage::evidence(config, request));
        }
    }
    point(config, "previous_retained")?;
    Ok(receipt)
}

fn point(_config: &RuntimeConfig, _name: &str) -> Result<()> {
    #[cfg(test)]
    {
        let mut points = tests::FAULTS.lock().unwrap();
        if points
            .get(&_config.state_root)
            .is_some_and(|name| *name == _name)
        {
            points.remove(&_config.state_root);
            return Err(RuntimeError::unavailable("injected_crash", _name));
        }
    }
    Ok(())
}

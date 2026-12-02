use super::{
    cleanup::{isolate, queue_tree},
    conflict, io, point, preparation,
    preparation::DirectoryIdentity,
    recovery_conflict, require_live_target, tree, Proof, Stage,
};
use crate::{
    agent_filesystem::io as fd,
    config::RuntimeConfig,
    failure::{Result, RuntimeError},
};
use layer3_adapter::{AgentSkillInstallReceipt, AgentSkillInstallRequest};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    os::unix::fs::OpenOptionsExt as _,
    path::Path,
};

pub(super) fn load_proof(path: &Path, request: &AgentSkillInstallRequest) -> Result<Option<Proof>> {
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

/// The predecessor journal has a request-bound preparation attempt and two
/// tree digests, but no directory identity or private publication receipt.
pub(super) fn recover(
    config: &RuntimeConfig,
    request: &AgentSkillInstallRequest,
    target: (&Path, &File, &File),
    paths: (&Path, &Path),
    evidence: (&Result<Option<Proof>>, Option<&AgentSkillInstallReceipt>),
    check: &(impl Fn() -> Result<()> + Sync),
) -> Result<bool> {
    let (parent, skills, installed) = target;
    let (stage, proof_path) = paths;
    let (proof, receipt) = evidence;
    let reservation = Stage::evidence(config, request);
    if Stage::has_preparation(&reservation)? || present(&reservation.with_extension("publication"))?
    {
        return Ok(false);
    }
    let isolation = proof_path.with_extension("interrupted-stage");
    let proof = match proof {
        Ok(None) if receipt.is_none() => {
            if present(stage)? && preparation::used(proof_path, request)?.0 != 0 {
                return Err(recovery_conflict());
            }
            remove_isolation_record(&isolation)?;
            return Ok(false);
        }
        Ok(Some(proof))
            if proof.candidate_directory.is_none()
                && proof.previous_directory.is_none()
                && proof.comparison_directory.is_none()
                && proof.comparison_tree.is_none() =>
        {
            proof
        }
        Ok(Some(_)) => return Ok(false),
        _ => return Err(recovery_conflict()),
    };
    let (count, interrupted) =
        preparation::used(proof_path, request).map_err(|_| recovery_conflict())?;
    if count == 0 || interrupted.is_some() {
        return Err(recovery_conflict());
    }
    let staged = if present(stage)? {
        Some(tree::directory(stage).map_err(|_| recovery_conflict())?)
    } else {
        None
    };
    let displaced = match &staged {
        Some(directory) if child_present(directory, "new")? => {
            Some(tree::child_directory(directory, "new").map_err(|_| recovery_conflict())?)
        }
        _ => None,
    };
    let previous = request
        .upgrade
        .as_ref()
        .and_then(|upgrade| upgrade.previous_receipt.as_ref());

    if let Some(receipt) = receipt {
        if let Some(directory) = &displaced {
            let staged_receipt = tree::read_receipt(directory).map_err(|_| recovery_conflict())?;
            if staged_receipt
                .as_ref()
                .is_some_and(|staged| Some(staged) != previous)
            {
                // This includes the matching receipt still under the staging name.
                return Err(recovery_conflict());
            }
        }
        let installed_matches = digest_matches(installed, Some(receipt), &proof.new_tree);
        let displaced_matches = displaced
            .as_ref()
            .is_some_and(|directory| digest_matches(directory, previous, &proof.previous_tree));
        if !(installed_matches || displaced_matches) {
            return Err(recovery_conflict());
        }
        if let (Some(staged), Some(displaced)) = (&staged, &displaced) {
            tree::require_child(staged, "new", displaced).map_err(|_| recovery_conflict())?;
            tree::require_directory(&tree::directory(stage)?, staged)
                .map_err(|_| recovery_conflict())?;
        }
        return Ok(true);
    }

    if !digest_matches(installed, previous, &proof.previous_tree) {
        return Err(recovery_conflict());
    }
    check()?;
    require_live_target(parent, skills, &request.skill.id, installed)
        .map_err(|_| recovery_conflict())?;
    let receipt = AgentSkillInstallReceipt::from_request(request);
    retire_stage(
        config,
        (stage, &isolation),
        staged.as_ref(),
        &request.request_sha256,
        |isolated| reclaimable_stage(isolated, &receipt, proof),
    )?;
    // Clear the obsolete preparation proof after removing its stage from the
    // active name. Keep the attempt record to preserve the retry budget.
    crate::fs_durability::remove_file(proof_path).map_err(io)?;
    remove_isolation_record(&isolation)?;
    Err(RuntimeError::unavailable(
        "agent_skill_upgrade_unavailable",
        "interrupted predecessor skill preparation was retired; retry the operation",
    ))
}

fn digest_matches(
    directory: &File,
    receipt: Option<&AgentSkillInstallReceipt>,
    expected: &str,
) -> bool {
    // Directory enumeration consumes the descriptor's stream position.
    crate::agent_attachment::open_at(directory, ".", libc::O_RDONLY | libc::O_DIRECTORY, 0)
        .map_err(io)
        .and_then(|fresh| tree::digest_open(&fresh, receipt))
        .is_ok_and(|digest| digest == expected)
}

fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io(error)),
    }
}

fn child_present(parent: &File, name: &str) -> Result<bool> {
    match fd::stat(parent, name) {
        Ok(_) => Ok(true),
        Err(error) if error.code == "file_not_found" => Ok(false),
        Err(error) => Err(error),
    }
}

fn reclaimable_stage(stage: &File, receipt: &AgentSkillInstallReceipt, proof: &Proof) -> bool {
    // Where the original contains extras, the old proof does not hash the
    // comparison archive independently. Keep that staging tree intact.
    !proof.retain_previous
        && fd::names(stage).is_ok_and(|entries| {
            entries.len() == 2
                && entries
                    .iter()
                    .all(|entry| matches!(entry.as_str(), "new" | "previous"))
        })
        && tree::child_directory(stage, "new")
            .is_ok_and(|candidate| digest_matches(&candidate, Some(receipt), &proof.new_tree))
        && tree::child_directory(stage, "previous")
            .is_ok_and(|comparison| digest_matches(&comparison, None, &proof.previous_tree))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StageIsolation {
    identity: DirectoryIdentity,
    name: String,
    reclaim: bool,
    isolated: bool,
}

fn retire_stage(
    config: &RuntimeConfig,
    paths: (&Path, &Path),
    staged: Option<&File>,
    request: &str,
    reclaimable: impl FnOnce(&File) -> bool,
) -> Result<()> {
    let (stage, isolation) = paths;
    let path = stage.parent().expect("skill stage parent");
    let parent = tree::directory(path).map_err(|_| recovery_conflict())?;
    let saved = read_isolation_record(isolation)?;
    let prefix = format!("{request}-interrupted");
    let mut saved = match (saved, staged) {
        (Some(saved), None) => saved,
        (Some(saved), Some(staged))
            if !saved.isolated && DirectoryIdentity::from_file(staged)? == saved.identity =>
        {
            saved
        }
        (None, Some(staged)) => {
            let saved = StageIsolation {
                identity: DirectoryIdentity::from_file(staged)?,
                name: vacant_isolation_name(&parent, &prefix)?,
                reclaim: false,
                isolated: false,
            };
            crate::agent_skill_install::publish_record(
                isolation,
                &serde_json::to_vec(&saved).expect("serializable stage isolation"),
            )?;
            saved
        }
        _ => return Err(recovery_conflict()),
    };
    let valid_name = saved.name == prefix
        || saved
            .name
            .strip_prefix(&prefix)
            .and_then(|suffix| suffix.strip_prefix('-'))
            .and_then(|suffix| suffix.parse::<usize>().ok())
            .is_some_and(|index| {
                crate::agent_attachment::staging_name(&prefix, index) == saved.name
            });
    if !valid_name {
        return Err(recovery_conflict());
    }
    // Legacy preparation never recorded child identities. Isolate its data
    // intact outside the active name, including any owner additions.
    if let Some(staged) = staged {
        tree::require_child(&parent, request, staged).map_err(|_| recovery_conflict())?;
        if child_present(&parent, &saved.name)? {
            saved.name = vacant_isolation_name(&parent, &prefix)?;
            save_isolation_record(isolation, &saved)?;
        }
        if !isolate(&parent, request, &parent, &saved.name, saved.identity)? {
            return Err(recovery_conflict());
        }
    }
    let isolated = child_present(&parent, &saved.name)?
        .then(|| tree::child_directory(&parent, &saved.name))
        .transpose()
        .map_err(|_| recovery_conflict())?;
    if child_present(&parent, request)? {
        return Err(recovery_conflict());
    }
    if let Some(isolated) = isolated {
        if DirectoryIdentity::from_file(&isolated)? != saved.identity {
            return Err(recovery_conflict());
        }
        if !saved.isolated {
            parent.sync_all().map_err(io)?;
            saved.isolated = true;
            save_isolation_record(isolation, &saved)?;
        }
        point(config, "predecessor_stage_isolated")?;
        if reclaimable(&isolated) {
            saved.reclaim = true;
            save_isolation_record(isolation, &saved)?;
            queue_tree(&config.home, path, &parent, &saved.name, &isolated, request)?;
        }
    } else if !saved.isolated || !saved.reclaim {
        return Err(recovery_conflict());
    }
    Ok(())
}

fn vacant_isolation_name(parent: &File, prefix: &str) -> Result<String> {
    for name in crate::agent_attachment::staging_names(prefix.to_owned()) {
        if !child_present(parent, &name)? {
            return Ok(name);
        }
    }
    Err(crate::agent_attachment::staging_exhausted())
}

fn save_isolation_record(path: &Path, record: &StageIsolation) -> Result<()> {
    crate::agent_skill_install::replace_record(
        path,
        &serde_json::to_vec(record).expect("serializable stage isolation"),
    )
}

fn read_isolation_record(path: &Path) -> Result<Option<StageIsolation>> {
    let state = tree::directory(path.parent().expect("skill upgrade evidence parent"))?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(recovery_conflict)?;
    match fd::read_regular(&state, name, 256) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| recovery_conflict()),
        Err(error) if error.code == "file_not_found" => Ok(None),
        Err(error) => Err(error),
    }
}

fn remove_isolation_record(path: &Path) -> Result<()> {
    match crate::fs_durability::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io(error)),
    }
}

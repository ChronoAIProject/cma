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
use crate::agent_skill_install::file_fault;
use cma_runtime::skill_custody::missing_entry;
use cma_runtime::skill_destination::stage_absent;
use cma_runtime::skill_exchange::{
    isolation_candidate, reclaim_recorded, resume_unrecorded, sealed_attempt,
};
use cma_runtime::skill_preparation::{
    isolation_binding, proof_digest, proof_file, proof_request, published_tree,
    tree_evidence,
};
use cma_runtime::skill_recovery::{
    isolation_commit, legacy_search, new_isolation, predecessor_origin, probe_unrecorded,
    reclaim_permitted, resume_isolation, retired_source, stage_member, stage_width, Recovery,
};
use cma_runtime_wire::agent_skill_install::{AgentSkillInstallReceipt, AgentSkillInstallRequest};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    os::unix::fs::OpenOptionsExt as _,
    path::Path,
};

// Covers two u64 identities, the request and tree digests, and the full usize suffix.
const MAX_ISOLATION_RECORD_BYTES: u64 = 512;

// formal: core — Read a bounded predecessor record and check its request and all supplied tree digests. | skill_preparation::proof_file
pub(super) fn load_proof(path: &Path, request: &AgentSkillInstallRequest) -> Result<Option<Proof>> {
    match std::fs::symlink_metadata(path) {
        Err(error) if stage_absent(file_fault(&error)) => return Ok(None),
        Err(error) => return Err(io(error)),
        Ok(m) if proof_file(m.is_file(), m.is_symlink(), m.len()) => {}
        _ => return Err(conflict("invalid upgrade evidence")),
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(io)?;
    let proof: Proof =
        serde_json::from_reader(file).map_err(|_| conflict("invalid upgrade evidence"))?;
    if !proof_request(&proof.request_sha256, &request.request_sha256)
        || !proof_digest(proof.previous_tree.as_bytes())
        || !proof_digest(proof.new_tree.as_bytes())
        || proof
            .comparison_tree
            .as_ref()
            .is_some_and(|value| !proof_digest(value.as_bytes()))
    {
        return Err(conflict("upgrade evidence belongs to another request"));
    }
    Ok(Some(proof))
}

/// The predecessor journal has a request-bound preparation attempt and two
/// tree digests, but no directory identity or private publication receipt.
pub(super) async fn recover(
    runtime: (&RuntimeConfig, &reqwest::Client),
    request: &AgentSkillInstallRequest,
    target: (&Path, &File, &File),
    paths: (&Path, &Path),
    evidence: (&Result<Option<Proof>>, Option<&AgentSkillInstallReceipt>),
    check: &(impl Fn() -> Result<()> + Sync),
) -> Result<bool> {
    let (config, client) = runtime;
    let (parent, skills, installed) = target;
    let (stage, proof_path) = paths;
    let (proof, receipt) = evidence;
    let reservation = Stage::evidence(config, request);
    let prepared = Stage::has_preparation(&reservation)?;
    let publication = if prepared {
        None
    } else {
        Some(present(&reservation.with_extension("publication"))?)
    };
    if !legacy_search(prepared, publication) {
        return Ok(false);
    }
    let isolation = proof_path.with_extension("interrupted-stage");
    let observed_proof = proof.as_ref().map_err(|_| ()).map(|record| {
        record.as_ref().map(|record| {
            (
                record.candidate_directory.is_some(),
                record.previous_directory.is_some(),
                record.comparison_directory.is_some(),
                record.comparison_tree.is_some(),
            )
        })
    });
    let proof = match predecessor_origin(observed_proof, receipt.map(|_| ())) {
        Recovery::Unrecorded => None,
        Recovery::Recorded => proof.as_ref().map_err(|_| recovery_conflict())?.as_ref(),
        Recovery::Current => return Ok(false),
        Recovery::Conflict => return Err(recovery_conflict()),
    };
    let (count, interrupted) =
        preparation::used(proof_path, request).map_err(|_| recovery_conflict())?;
    let record = proof.map(|_| ());
    let isolated = if proof.is_none() {
        Some(present(&isolation)?)
    } else {
        None
    };
    let source = if matches!(isolated, Some(false)) && probe_unrecorded(count) {
        Some(present(stage)?)
    } else {
        None
    };
    if !resume_unrecorded(record, isolated, count, source) {
        return Ok(false);
    }
    if !sealed_attempt(
        record,
        isolated,
        count,
        source,
        interrupted.as_ref().map(|_| ()),
    ) {
        return Err(recovery_conflict());
    }
    let staged = if present(stage)? {
        Some(tree::directory(stage).map_err(|_| recovery_conflict())?)
    } else {
        None
    };
    let upgrade = request.upgrade.as_ref().expect("upgrade intent checked");
    let previous = upgrade.previous_receipt.as_ref();

    if let Some(receipt) = receipt {
        let proof = proof.ok_or_else(recovery_conflict)?;
        let displaced = match &staged {
            Some(directory) if child_present(directory, "new")? => {
                Some(tree::child_directory(directory, "new").map_err(|_| recovery_conflict())?)
            }
            _ => None,
        };
        if let Some(directory) = &displaced {
            let staged_receipt = tree::read_receipt(directory).map_err(|_| recovery_conflict())?;
            if let Some(staged_receipt) = staged_receipt.as_ref() {
                if !previous
                    .is_some_and(|previous| tree::matches_receipt(Some(staged_receipt), previous))
                {
                    // This includes the matching receipt still under the staging name.
                    return Err(recovery_conflict());
                }
            }
        }
        let installed_matches = digest_matches(installed, Some(receipt), &proof.new_tree);
        let displaced_matches = displaced
            .as_ref()
            .is_some_and(|directory| digest_matches(directory, previous, &proof.previous_tree));
        if !published_tree(installed_matches, displaced_matches) {
            return Err(recovery_conflict());
        }
        if let (Some(staged), Some(displaced)) = (&staged, &displaced) {
            tree::require_child(staged, "new", displaced).map_err(|_| recovery_conflict())?;
            tree::require_directory(&tree::directory(stage)?, staged)
                .map_err(|_| recovery_conflict())?;
        }
        return Ok(true);
    }

    let original_digest = if let Some(proof) = proof {
        proof.previous_tree.clone()
    } else if let Some(saved) = read_isolation_record(&isolation)? {
        saved.original_digest
    } else {
        verify_preproof_original(
            (config, client),
            request,
            stage.parent().expect("skill stage parent"),
            installed,
            check,
        )
        .await?
    };
    if !digest_matches(installed, previous, &original_digest) {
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
        &original_digest,
        |isolated| {
            reclaim_recorded(proof.map(|record| record.retain_previous))
                && proof.is_some_and(|record| reclaimable_stage(isolated, &receipt, record))
        },
    )?;
    // Clear the obsolete preparation proof after removing its stage from the
    // active name. Keep the attempt record to preserve the retry budget.
    remove_record(proof_path)?;
    remove_record(&isolation)?;
    Err(RuntimeError::unavailable(
        "agent_skill_upgrade_unavailable",
        "interrupted predecessor skill preparation was retired; retry the operation",
    ))
}

async fn verify_preproof_original(
    (config, client): (&RuntimeConfig, &reqwest::Client),
    request: &AgentSkillInstallRequest,
    stage_parent: &Path,
    installed: &File,
    check: &(impl Fn() -> Result<()> + Sync),
) -> Result<String> {
    check()?;
    let upgrade = request.upgrade.as_ref().expect("upgrade intent checked");
    let key = format!(
        "{:x}",
        Sha256::digest(format!(
            "predecessor-verification:{}",
            request.request_sha256
        ))
    );
    let evidence = config.state_root.join(format!("skill-stage-{key}.json"));
    if let Some(previous) = Stage::read(config, &evidence, stage_parent, &key)? {
        previous.clean(&evidence)?;
    }
    let scratch = Stage::reserve(config, &evidence, stage_parent, &key)?;
    let result = async {
        let archive = tree::install_staged_archive(
            config,
            client,
            &upgrade.previous,
            &scratch,
            "previous",
            check,
        )
        .await?;
        let (original, _) =
            tree::prove_previous(&archive, installed, upgrade.previous_receipt.as_ref())?;
        Ok::<_, RuntimeError>(original.digest())
    }
    .await;
    scratch.clean(&evidence)?;
    Stage::finish_search(&evidence)?;
    result.map_err(|_| recovery_conflict())
}

// formal: core — Reopen the directory and pass a failed digest observation as absence. | skill_preparation::tree_evidence
fn digest_matches(
    directory: &File,
    receipt: Option<&AgentSkillInstallReceipt>,
    expected: &str,
) -> bool {
    // Directory enumeration consumes the descriptor's stream position.
    let actual =
        crate::agent_attachment::open_at(directory, ".", libc::O_RDONLY | libc::O_DIRECTORY, 0)
            .map_err(io)
            .and_then(|fresh| tree::digest_open(&fresh, receipt))
            .ok();
    tree_evidence(actual.as_deref(), expected)
}

// formal: core — Propagate stat errors except absence before looking for a predecessor. | skill_destination::stage_absent
fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if stage_absent(file_fault(&error)) => Ok(false),
        Err(error) => Err(io(error)),
    }
}

// formal: core — Only the checked missing-entry code makes a failed stat absent. | skill_custody::missing_entry
fn child_present(parent: &File, name: &str) -> Result<bool> {
    match fd::stat(parent, name) {
        Ok(_) => Ok(true),
        Err(error) if missing_entry(&error.code) => Ok(false),
        Err(error) => Err(error),
    }
}

// formal: core — Check the exact recovered tree names and compare the two reopened trees before reclaiming. | skill_recovery::stage_member
fn reclaimable_stage(stage: &File, receipt: &AgentSkillInstallReceipt, proof: &Proof) -> bool {
    // Where the original contains extras, the old proof does not hash the
    // comparison archive independently. Keep that staging tree intact.
    let entries = if proof.retain_previous {
        None
    } else {
        fd::names(stage).ok()
    };
    reclaim_permitted(proof.retain_previous, entries.as_ref().map(Vec::len))
        && entries.is_some_and(|entries| {
            stage_width(entries.len()) && entries.iter().all(|entry| stage_member(entry))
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
    original_digest: String,
    reclaim: bool,
    isolated: bool,
}

fn retire_stage(
    config: &RuntimeConfig,
    paths: (&Path, &Path),
    staged: Option<&File>,
    request: &str,
    original_digest: &str,
    reclaimable: impl FnOnce(&File) -> bool,
) -> Result<()> {
    let (stage, isolation) = paths;
    let path = stage.parent().expect("skill stage parent");
    let parent = tree::directory(path).map_err(|_| recovery_conflict())?;
    let saved = read_isolation_record(isolation)?;
    let prefix = format!("{request}-interrupted");
    let stage_observation = staged.map(|_| ());
    let create = new_isolation(saved.as_ref().map(|_| ()), stage_observation);
    let mut saved = match (saved, staged) {
        (Some(saved), stage) if resume_isolation(saved.isolated, stage_observation) => {
            if let Some(stage) = stage {
                if !saved.identity.matches(&config.home, stage)? {
                    return Err(recovery_conflict());
                }
            }
            saved
        }
        (None, Some(staged)) if create => {
            let saved = StageIsolation {
                identity: DirectoryIdentity::on_volume(&config.home, staged)?,
                name: vacant_isolation_name(&parent, &prefix)?,
                original_digest: original_digest.to_owned(),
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
    let numbered = saved
        .name
        .strip_prefix(&prefix)
        .and_then(|suffix| suffix.strip_prefix('-'))
        .and_then(|suffix| suffix.parse::<usize>().ok())
        .map(|index| crate::agent_attachment::staging_name(&prefix, index));
    if !isolation_binding(
        &saved.name,
        &prefix,
        numbered.as_deref(),
        &saved.original_digest,
        original_digest,
    ) {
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
        if !isolate(
            &config.home,
            &parent,
            request,
            &parent,
            &saved.name,
            saved.identity,
        )? {
            return Err(recovery_conflict());
        }
    }
    let isolated = child_present(&parent, &saved.name)?
        .then(|| tree::child_directory(&parent, &saved.name))
        .transpose()
        .map_err(|_| recovery_conflict())?;
    let active = child_present(&parent, request)?;
    let held = isolated.as_ref().map(|_| ());
    if !retired_source(active, held, saved.isolated, saved.reclaim) {
        return Err(recovery_conflict());
    }
    let commit = isolation_commit(saved.isolated, held);
    if let Some(isolated) = isolated {
        if !saved.identity.matches(&config.home, &isolated)? {
            return Err(recovery_conflict());
        }
        if commit {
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
    }
    Ok(())
}

// formal: core — Use only the first absent isolation name and preserve every other observation error. | skill_exchange::isolation_candidate
fn vacant_isolation_name(parent: &File, prefix: &str) -> Result<String> {
    for name in crate::agent_attachment::staging_names(prefix.to_owned()) {
        let probe = fd::stat(parent, &name);
        if isolation_candidate(probe.as_ref().err().map(|error| error.code.as_str())) {
            return Ok(name);
        }
        probe?;
    }
    Err(crate::agent_attachment::staging_exhausted())
}

// formal: core — Serialize the held stage identity and commit through the checked private record. | skill_destination::pending_record
fn save_isolation_record(path: &Path, record: &StageIsolation) -> Result<()> {
    crate::agent_skill_install::replace_record(
        path,
        &serde_json::to_vec(record).expect("serializable stage isolation"),
    )
}

// formal: core — Read one bounded record and treat only the missing-entry code as absent. | skill_custody::missing_entry
fn read_isolation_record(path: &Path) -> Result<Option<StageIsolation>> {
    let state = tree::directory(path.parent().expect("skill upgrade evidence parent"))?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(recovery_conflict)?;
    match fd::read_regular(&state, name, MAX_ISOLATION_RECORD_BYTES) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| recovery_conflict()),
        Err(error) if missing_entry(&error.code) => Ok(None),
        Err(error) => Err(error),
    }
}

// formal: core — Ignore only an already removed predecessor journal file. | skill_destination::stage_absent
fn remove_record(path: &Path) -> Result<()> {
    match crate::fs_durability::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if stage_absent(file_fault(&error)) => Ok(()),
        Err(error) => Err(io(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_predecessor_isolation_record_round_trips() {
        let directory = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-skill-isolation-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("proof.interrupted-stage");
        let record = StageIsolation {
            identity: serde_json::from_value(serde_json::json!([u64::MAX, u64::MAX])).unwrap(),
            name: format!("{}-interrupted-{}", "b".repeat(64), usize::MAX),
            original_digest: "a".repeat(64),
            reclaim: false,
            isolated: false,
        };
        assert!(serde_json::to_vec(&record).unwrap().len() > 256);
        save_isolation_record(&path, &record).unwrap();
        let restored = read_isolation_record(&path).unwrap().unwrap();
        assert!(restored.identity == record.identity);
        assert_eq!(restored.name, record.name);
        assert_eq!(restored.original_digest, record.original_digest);
        assert!(!restored.reclaim && !restored.isolated);
        fs::remove_dir_all(directory).unwrap();
    }
}

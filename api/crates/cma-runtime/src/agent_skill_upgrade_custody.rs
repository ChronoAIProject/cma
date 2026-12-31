use super::super::{
    cleanup::{isolate, queue_tree, unlink},
    tree,
    tree::open_entry,
};
use super::{path_name, remove_record, DirectoryIdentity, Stage};
use crate::{
    agent_filesystem::io as fd,
    agent_skill_install::{io_error, publish_record, rejected, replace_record},
    failure::{Result, RuntimeError},
};
use cma_runtime::skill_custody::{allocation_name, missing_entry, state_volume, vacant_directory};
use cma_runtime::skill_recovery::{allocation_retry, extraction_queued, settled_empty};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    os::fd::AsRawFd as _,
    path::{Path, PathBuf},
};

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct Allocation {
    parent: DirectoryIdentity,
    name: String,
}

fn blocked() -> RuntimeError {
    RuntimeError::unavailable(
        "agent_skill_install_unavailable",
        "skill allocation custody is unresolved",
    )
}

impl Stage {
    // formal: core — Select the state volume only for the extraction entry. | skill_custody::state_volume
    fn entry_volume(&self, entry: &str) -> &Path {
        if state_volume(entry) {
            self.evidence.parent().expect("state root")
        } else {
            &self.home
        }
    }

    fn entry_record(&self, entry: &str) -> PathBuf {
        self.evidence
            .with_file_name(format!("{}.json", self.cleanup_name(entry)))
    }

    // formal: core — Publish the identity read on the selected entry volume. | skill_custody::volume_directory
    pub(in crate::agent_skill_upgrade) fn remember_entry(
        &self,
        entry: &str,
        directory: &File,
    ) -> Result<()> {
        let identity = DirectoryIdentity::on_volume(self.entry_volume(entry), directory)?;
        publish_record(
            &self.entry_record(entry),
            &serde_json::to_vec(&identity).expect("serializable directory identity"),
        )
    }

    pub(in crate::agent_skill_upgrade) fn forget_entry(&self, entry: &str) -> Result<()> {
        remove_record(&self.entry_record(entry))
    }

    pub(in crate::agent_skill_upgrade) fn copy_location(&self, entry: &str) -> (&File, String) {
        (&self.private, self.cleanup_name(&format!("copy-{entry}")))
    }

    // formal: core — Read a private identity and map only the missing file code to absent evidence. | skill_custody::missing_entry
    fn recorded_entry(&self, entry: &str) -> Result<Option<DirectoryIdentity>> {
        let record = self.entry_record(entry);
        let state = tree::directory(record.parent().expect("evidence parent"))?;
        match fd::read_regular(&state, path_name(&record)?, 128) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| rejected("invalid skill entry custody")),
            Err(error) if missing_entry(&error.code) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn allocation_path(&self, entry: &str) -> PathBuf {
        self.entry_record(entry).with_extension("allocate")
    }

    // formal: core — Decode the saved allocation and check its exact name before opening the recorded parent. | skill_custody::allocation_name
    fn allocation(&self, entry: &str, parent: &File, name: &str) -> Result<bool> {
        let path = self.allocation_path(entry);
        let state = tree::directory(path.parent().expect("evidence parent"))?;
        match fd::read_regular(&state, path_name(&path)?, 512) {
            Ok(bytes)
                if {
                    let saved: Allocation =
                        serde_json::from_slice(&bytes).map_err(|_| blocked())?;
                    allocation_name(&saved.name, name)
                        && saved.parent.matches(self.entry_volume(entry), parent)?
                } =>
            {
                Ok(true)
            }
            Ok(_) => Err(blocked()),
            Err(error) if missing_entry(&error.code) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(in crate::agent_skill_upgrade) fn create_private_entry(
        &self,
        parent: &File,
        name: &str,
        entry: &str,
    ) -> Result<File> {
        if !self.allocation(entry, parent, name)? {
            match fd::stat(parent, name) {
                Ok(_) => return Err(blocked()),
                Err(error) if missing_entry(&error.code) => {}
                Err(error) => return Err(error),
            }
            let record = Allocation {
                parent: DirectoryIdentity::on_volume(self.entry_volume(entry), parent)?,
                name: name.to_owned(),
            };
            publish_record(
                &self.allocation_path(entry),
                &serde_json::to_vec(&record).expect("allocation"),
            )?;
        }
        let encoded = std::ffi::CString::new(name)
            .map_err(std::io::Error::other)
            .map_err(io_error)?;
        // The intent names an absent entry in the retained private parent.
        if unsafe { libc::mkdirat(parent.as_raw_fd(), encoded.as_ptr(), 0o700) } != 0 {
            let error = std::io::Error::last_os_error();
            if !allocation_retry(error.raw_os_error(), libc::EEXIST) {
                return Err(io_error(error));
            }
        }
        parent.sync_all().map_err(io_error)?;
        let directory = open_entry(parent, name)?.ok_or_else(blocked)?;
        if !vacant_directory(fd::names(&directory)?.len()) {
            return Err(blocked());
        }
        self.remember_entry(entry, &directory)?;
        remove_record(&self.allocation_path(entry))?;
        Ok(directory)
    }

    // formal: core — Recover a held identity or record only a vacant new directory before releasing the allocation. | skill_custody::vacant_directory
    fn recover_allocation(&self, entry: &str, parent: &File, name: &str) -> Result<()> {
        if !self.allocation(entry, parent, name)? {
            return Ok(());
        }
        if let Some(directory) = open_entry(parent, name)? {
            if let Some(identity) = self.recorded_entry(entry)? {
                if !identity.matches(self.entry_volume(entry), &directory)? {
                    return Err(blocked());
                }
            } else {
                if !vacant_directory(fd::names(&directory)?.len()) {
                    return Err(blocked());
                }
                self.remember_entry(entry, &directory)?;
            }
        } else {
            match fd::stat(parent, name) {
                Err(error) if missing_entry(&error.code) => {}
                Ok(_) => return Err(blocked()),
                Err(error) => return Err(error),
            }
        }
        remove_record(&self.allocation_path(entry))
    }

    pub(in crate::agent_skill_upgrade) fn clean_extraction(&self) -> Result<()> {
        let state_root = self.evidence.parent().expect("evidence parent");
        let state = tree::directory(state_root)?;
        let scratch = self.extraction_name();
        self.recover_allocation("extract", &state, &scratch)?;
        let Some(identity) = self.recorded_entry("extract")? else {
            return Ok(());
        };
        let isolated = format!("{scratch}-cleanup");
        let legacy = self.legacy_cleanup_name("extract");
        let operation = self.cleanup_operation()?;
        let queue = |name: &str| -> Result<bool> {
            if let Some(directory) = open_entry(&state, name)? {
                if identity.matches(state_root, &directory)? {
                    queue_tree(state_root, state_root, &state, name, &directory, operation)?;
                    return Ok(true);
                }
            }
            Ok(false)
        };
        for name in [&isolated, &format!("{legacy}-cleanup")] {
            queue(name)?;
        }
        for source in [&scratch, &legacy] {
            let moved = isolate(state_root, &state, source, &state, &isolated, identity)?;
            let queued = if moved { Some(queue(&isolated)?) } else { None };
            if !extraction_queued(moved, queued) {
                return Err(blocked());
            }
        }
        self.forget_entry("extract")
    }

    fn cleanup_operation(&self) -> Result<&str> {
        self.evidence
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.strip_prefix("skill-stage-"))
            .ok_or_else(|| rejected("invalid skill evidence name"))
    }

    pub(crate) fn clean(&self, evidence: &Path) -> Result<()> {
        let private = &self.private;
        let expected = DirectoryIdentity(self.identity.device, self.identity.inode);
        let cleanup = self.cleanup_name("stage");
        let pending = path_name(&self.pending)?;
        let name = path_name(&self.path)?;
        self.clean_extraction()?;
        for entry in ["candidate", "previous", "new"] {
            let (_, copy_name) = self.copy_location(entry);
            self.recover_allocation(entry, private, &copy_name)?;
            if let Some(identity) = self.recorded_entry(entry)? {
                self.clean_entry(entry, identity, |_| true)?;
                self.forget_entry(entry)?;
            }
        }
        for (parent, candidate) in [(&self.parent, name), (private, pending)] {
            remove_empty(&self.home, private, &cleanup, expected)?;
            remove_empty(
                &self.home,
                private,
                &self.legacy_cleanup_name("stage"),
                expected,
            )?;
            if let Some(directory) = open_entry(parent, candidate)? {
                if expected.matches(&self.home, &directory)? {
                    if vacant_directory(fd::names(&directory)?.len()) {
                        if isolate(&self.home, parent, candidate, private, &cleanup, expected)? {
                            remove_empty(&self.home, private, &cleanup, expected)?;
                        }
                    } else {
                        let retained = self.entry_record("retained");
                        let record = serde_json::to_vec(&(&self.path, self.identity))
                            .expect("retained stage identity");
                        replace_record(&retained, &record)?;
                    }
                }
            }
        }
        remove_record(evidence)?;
        remove_record(&evidence.with_extension("allocate"))
    }

    pub(super) fn cleanup_name(&self, kind: &str) -> String {
        format!(
            "{}-{:x}-{:x}-{:x}-{kind}",
            self.pending
                .file_name()
                .expect("pending stage name")
                .to_string_lossy(),
            self.identity.device,
            self.identity.inode,
            self.identity.attempt
        )
    }

    fn legacy_cleanup_name(&self, kind: &str) -> String {
        format!(
            "{}-{:x}-{:x}-{kind}",
            self.pending
                .file_name()
                .expect("pending stage name")
                .to_string_lossy(),
            self.identity.device,
            self.identity.inode
        )
    }

    pub(in crate::agent_skill_upgrade) fn clean_entry(
        &self,
        entry: &str,
        expected: DirectoryIdentity,
        matches_content: impl Fn(&File) -> bool,
    ) -> Result<()> {
        let private = &self.private;
        let private_path = self.pending.parent().expect("skill staging root");
        let operation = self.cleanup_operation()?;
        let isolated_name = self.cleanup_name(entry);
        let observed = |parent: &File, name: &str| -> Result<Option<File>> {
            let Some(directory) = open_entry(parent, name)? else {
                return Ok(None);
            };
            if expected.matches(&self.home, &directory)? && matches_content(&directory) {
                Ok(Some(directory))
            } else {
                Ok(None)
            }
        };
        for name in [&isolated_name, &self.legacy_cleanup_name(entry)] {
            if let Some(isolated) = observed(private, name)? {
                queue_tree(
                    &self.home,
                    private_path,
                    private,
                    name,
                    &isolated,
                    operation,
                )?;
            }
        }
        let (_, copy_name) = self.copy_location(entry);
        if let Some(copy) = observed(private, &copy_name)? {
            queue_tree(
                &self.home,
                private_path,
                private,
                &copy_name,
                &copy,
                operation,
            )?;
        }
        if let Some(stage) = open_entry(&self.parent, path_name(&self.path)?)? {
            if self.identity.matches(&self.home, &stage)?
                && observed(&stage, entry)?.is_some()
                && isolate(&self.home, &stage, entry, private, &isolated_name, expected)?
            {
                let isolated = observed(private, &isolated_name)?.ok_or_else(blocked)?;
                queue_tree(
                    &self.home,
                    private_path,
                    private,
                    &isolated_name,
                    &isolated,
                    operation,
                )?;
            }
        }
        Ok(())
    }

    pub(in crate::agent_skill_upgrade) fn clean_empty(&self, evidence: &Path) -> Result<()> {
        let cleanup = self.cleanup_name("settled");
        let expected = DirectoryIdentity(self.identity.device, self.identity.inode);
        let entries = self
            .open()
            .ok()
            .and_then(|directory| fd::names(&directory).ok())
            .map(|entries| entries.len());
        if settled_empty(entries) {
            let _ = isolate(
                &self.home,
                &self.parent,
                path_name(&self.path)?,
                &self.private,
                &cleanup,
                expected,
            )?;
        }
        let legacy = self.legacy_cleanup_name("settled");
        let mut settled = false;
        for name in [&cleanup, &legacy] {
            if let Some(directory) = open_entry(&self.private, name)? {
                if expected.matches(&self.home, &directory)? {
                    unlink(&self.private, name, libc::AT_REMOVEDIR)?;
                    settled = true;
                }
            }
        }
        if settled {
            self.private.sync_all().map_err(io_error)?;
            for entry in ["previous", "new"] {
                self.forget_entry(entry)?;
            }
            remove_record(evidence)?;
            remove_record(&evidence.with_extension("allocate"))?;
        }
        Ok(())
    }
}

// formal: core — Observe the recorded directory before listing it and unlink only an empty match. | skill_custody::vacant_directory
fn remove_empty(home: &Path, parent: &File, name: &str, expected: DirectoryIdentity) -> Result<()> {
    if let Some(directory) = open_entry(parent, name)? {
        if expected.matches(home, &directory)? && vacant_directory(fd::names(&directory)?.len()) {
            unlink(parent, name, libc::AT_REMOVEDIR)?;
            parent.sync_all().map_err(io_error)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_skill_install::{
        self, root,
        tests::{cleanup, fixture},
        write_receipt,
    };
    use cma_runtime_wire::agent_skill_install::AgentSkillInstallReceipt;

    #[tokio::test]
    async fn active_preparation_requires_publication_evidence() {
        let (config, request) = fixture();
        let parent = root(&config, &request).unwrap();
        let evidence = Stage::evidence(&config, &request);
        let stage = Stage::reserve(
            &config,
            &evidence,
            &parent,
            &format!(".cma-skill-{}", request.request_sha256),
        )
        .unwrap();
        let target = parent.join(&request.skill.id);
        std::fs::create_dir(&target).unwrap();
        write_receipt(
            &tree::directory(&target).unwrap(),
            &AgentSkillInstallReceipt::from_request(&request),
        )
        .unwrap();
        assert!(
            agent_skill_install::install(&config, &reqwest::Client::new(), &request)
                .await
                .is_err()
        );
        assert!(stage.path.is_dir() && evidence.is_file());
        cleanup(&config);
    }

    #[test]
    fn retained_directory_identity_resumes_legacy_skill_allocation() {
        use std::os::unix::fs::MetadataExt;
        let (config, request) = fixture();
        let parent = root(&config, &request).unwrap();
        let evidence = Stage::evidence(&config, &request);
        let prefix = format!(".cma-skill-{}", request.request_sha256);
        let original = Stage::reserve(&config, &evidence, &parent, &prefix).unwrap();
        let metadata = original.private.metadata().unwrap();
        let old_device = metadata.dev() ^ 1;
        std::fs::write(
            evidence.with_extension("allocate"),
            format!("{old_device}:{}", metadata.ino()),
        )
        .unwrap();
        let mut record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&evidence).unwrap()).unwrap();
        record["device"] = old_device.into();
        std::fs::write(&evidence, serde_json::to_vec(&record).unwrap()).unwrap();
        let stage_path = original.path.clone();
        drop(original);
        let reopened = Stage::read(&config, &evidence, &parent, &prefix)
            .unwrap()
            .unwrap();
        reopened.require_current().unwrap();
        reopened.clean_empty(&evidence).unwrap();
        assert!(!stage_path.exists());
        assert!(!evidence.exists());
        cleanup(&config);
    }

    #[test]
    fn interrupted_private_allocation_and_occupied_isolation_recover() {
        for interrupted in [true, false] {
            let (config, request) = fixture();
            let parent = root(&config, &request).unwrap();
            let evidence = Stage::evidence(&config, &request);
            let prefix = format!(".cma-skill-{}", request.request_sha256);
            let stage = Stage::reserve(&config, &evidence, &parent, &prefix).unwrap();
            let state = tree::directory(&config.state_root).unwrap();
            let name = stage.extraction_name();
            let scratch = config.state_root.join(&name);
            if interrupted {
                let allocation = Allocation {
                    parent: DirectoryIdentity::from_file(&state).unwrap(),
                    name: name.clone(),
                };
                publish_record(
                    &stage.allocation_path("extract"),
                    &serde_json::to_vec(&allocation).unwrap(),
                )
                .unwrap();
                std::fs::create_dir(&scratch).unwrap();
            } else {
                let held = stage
                    .create_private_entry(&state, &name, "extract")
                    .unwrap();
                std::fs::write(scratch.join("payload"), b"original").unwrap();
                let occupied = config.state_root.join(format!("{name}-cleanup"));
                std::fs::create_dir(&occupied).unwrap();
                std::fs::write(occupied.join("owner"), b"retain").unwrap();
                let error = stage.clean(&evidence).unwrap_err();
                assert!(error.retryable && evidence.exists() && scratch.exists());
                tree::require_directory(&tree::directory(&scratch).unwrap(), &held).unwrap();
                assert_eq!(std::fs::read(occupied.join("owner")).unwrap(), b"retain");
                let legacy = config
                    .state_root
                    .join(format!("{}-cleanup", stage.legacy_cleanup_name("extract")));
                std::fs::rename(&scratch, legacy).unwrap();
            }
            let recovered = Stage::read(&config, &evidence, &parent, &prefix)
                .unwrap()
                .unwrap();
            recovered.clean(&evidence).unwrap();
            assert!(!scratch.exists() && !evidence.exists());
            let trash = config.state_root.join(".trash");
            let isolated: Vec<_> = std::fs::read_dir(trash)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect();
            assert_eq!(isolated.len(), 1);
            if !interrupted {
                assert_eq!(
                    std::fs::read(isolated[0].join("payload")).unwrap(),
                    b"original"
                );
            }
            let mut sweeper = crate::workspace_source::trash::SweepCursor::default();
            assert_eq!(sweeper.sweep(&config.state_root, 8).unwrap(), 1);
            assert!(!isolated[0].exists());
            cleanup(&config);
        }
    }

    #[test]
    fn owned_skill_candidate_moves_intact_to_home_trash() {
        let (config, request) = fixture();
        let parent = root(&config, &request).unwrap();
        let evidence = Stage::evidence(&config, &request);
        let prefix = format!(".cma-skill-{}", request.request_sha256);
        let stage = Stage::reserve(&config, &evidence, &parent, &prefix).unwrap();
        let candidate = stage.path.join("candidate");
        std::fs::create_dir(&candidate).unwrap();
        std::fs::write(candidate.join("payload"), b"original").unwrap();
        let held = tree::directory(&candidate).unwrap();
        stage.remember_entry("candidate", &held).unwrap();
        stage.clean(&evidence).unwrap();
        assert!(!candidate.exists() && !evidence.exists());
        let trash = std::fs::read_dir(config.home.join(".trash")).unwrap();
        let isolated = trash.into_iter().next().unwrap().unwrap().path();
        tree::require_directory(&tree::directory(&isolated).unwrap(), &held).unwrap();
        assert_eq!(
            std::fs::read(isolated.join("payload")).unwrap(),
            b"original"
        );
        let mut sweeper = crate::workspace_source::trash::SweepCursor::default();
        assert_eq!(sweeper.sweep(&config.home, 8).unwrap(), 1);
        assert!(!isolated.exists());
        cleanup(&config);
    }
}

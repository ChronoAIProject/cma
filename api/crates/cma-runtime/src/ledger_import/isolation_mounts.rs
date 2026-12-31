//! Mount topology validation for descriptor-relative output isolation.
use super::super::{invalid, invalid_guard, invalid_io};
#[cfg(target_os = "linux")]
use super::identity;
use super::{Directory, Proof, lineage};
use crate::failure::Result;
use cma_runtime::ledger_import_mounts::{
    MountLine, mount_can_observe, mount_count_allowed, mount_fields_present, mount_line,
    mount_nested_in_root, mount_path_step,
};
use std::path::PathBuf;

impl Proof {
    // formal: core — Check observed mount views and revalidate all topology fields before returning. | ledger_import_mounts::mount_topology_matches
    #[cfg(target_os = "linux")]
    pub(super) fn linux_mounts(&self, parent: &Directory) -> Result<()> {
        use cma_runtime::ledger_import_mounts::{
            MountTopology, mount_root_view_separate, mount_topology_matches,
        };

        // formal: no decision — Borrow all four native topology fields without filtering.
        fn topology(snapshot: &Snapshot) -> MountTopology<'_> {
            MountTopology {
                text: snapshot.text.as_bytes(),
                output_mount: snapshot.output_mount,
                root_mounts: &snapshot.root_mounts,
                ancestors: &snapshot.ancestors,
            }
        }

        let output = identity(parent)?;
        let devices = std::iter::once(output.0)
            .chain(self.roots.iter().map(|(_, id)| id.0))
            .map(device)
            .collect::<Vec<_>>();
        consistent_by(
            || self.snapshot(parent),
            |snapshot| {
                for ((_, id), mount) in self.roots.iter().zip(&snapshot.root_mounts) {
                    if !mount_root_view_separate(
                        *id,
                        *mount,
                        output.0,
                        snapshot.output_mount,
                        &snapshot.ancestors,
                    ) {
                        return Err(invalid_guard("isolation.linux_mounts.same_filesystem_view"));
                    }
                }
                self.mount_layout(&snapshot.text, &devices, device(output.0))
            },
            |before, after| mount_topology_matches(topology(before), topology(after)),
        )
    }

    // formal: core — Retain native mount observations only after confirming each protected directory identity. | filesystem_rules::descriptor_identity_matches
    #[cfg(target_os = "linux")]
    fn snapshot(&self, parent: &Directory) -> Result<Snapshot> {
        use cma_runtime::filesystem_rules::descriptor_identity_matches;

        let output_mount = mount_id(parent)?;
        let mut root_mounts = Vec::new();
        for (path, expected) in &self.roots {
            let directory = Directory::open(path)?;
            let observed = identity(&directory)?;
            if !descriptor_identity_matches(expected.0, expected.1, observed.0, observed.1) {
                return Err(super::super::changed());
            }
            root_mounts.push(mount_id(&directory)?);
        }
        Ok(Snapshot {
            text: mountinfo()?,
            output_mount,
            root_mounts,
            ancestors: lineage(parent)?,
        })
    }

    // formal: core — Read each native mount row, apply the bounded alias and output routing, and check the resulting ancestry. | ledger_import_mounts::mount_line
    fn mount_layout(&self, text: &str, devices: &[(u32, u32)], output: (u32, u32)) -> Result<()> {
        if !mount_count_allowed(text.lines().count()) {
            return Err(invalid_guard("isolation.mount_layout.mount_count_bound"));
        }
        for line in text.lines() {
            let fields = line.split(' ').take(6).collect::<Vec<_>>();
            if !mount_fields_present(fields.len()) {
                return Err(invalid_guard("isolation.mount_layout.mount_fields"));
            }
            let (major, minor) = fields[2].split_once(':').ok_or_else(invalid)?;
            let dev = (
                major.parse().map_err(|_| invalid())?,
                minor.parse().map_err(|_| invalid())?,
            );
            match mount_line(devices, dev, fields[3].as_bytes(), output) {
                MountLine::SubtreeAlias => {
                    // The importer has no mount/exclusion authority.
                    return Err(invalid_guard("isolation.mount_layout.no_subtree_alias"));
                }
                MountLine::Ignore => continue,
                MountLine::InspectOutput => {}
            }
            let path = mount_path(fields[4])?;
            // File mounts cannot contain an output directory.
            if std::fs::symlink_metadata(&path)
                .map_err(|e| invalid_io("isolation.mount_layout.symlink_metadata", e))?
                .is_file()
            {
                continue;
            }
            let ancestors = lineage(&Directory::open(&path)?)?;
            if self
                .roots
                .iter()
                .any(|(_, root)| mount_nested_in_root(&ancestors, *root))
            {
                return Err(invalid_guard(
                    "isolation.mount_layout.no_nested_protected_mount",
                ));
            }
        }
        Ok(())
    }
}

// Keep this independent of mountinfo I/O so the read/inspection race can be
// tested deterministically without requiring privileged mount operations.
// formal: core — Inspect and recheck the same observation, staying within the proved retry bound. | ledger_import_mounts::mount_can_observe
fn consistent_by<T>(
    mut snapshot: impl FnMut() -> Result<T>,
    mut inspect: impl FnMut(&T) -> Result<()>,
    same: impl Fn(&T, &T) -> bool,
) -> Result<()> {
    let mut attempt = 0;
    while mount_can_observe(attempt) {
        let before = snapshot()?;
        let inspected = inspect(&before);
        // A vanished mountpoint is not evidence of bad input when the mount
        // table changed underneath it. Equally, a successful old inspection
        // cannot certify a newly added alias. Recheck both outcomes.
        if same(&before, &snapshot()?) {
            return inspected;
        }
        tracing::debug!(
            attempt,
            "ledger import mount topology changed during isolation check"
        );
        attempt += 1;
    }
    Err(super::super::changed())
}

#[cfg(test)]
fn consistent<T: PartialEq>(
    snapshot: impl FnMut() -> Result<T>,
    inspect: impl FnMut(&T) -> Result<()>,
) -> Result<()> {
    consistent_by(snapshot, inspect, PartialEq::eq)
}

#[cfg(target_os = "linux")]
struct Snapshot {
    text: String,
    output_mount: u64,
    root_mounts: Vec<u64>,
    ancestors: Vec<(u64, u64)>,
}

// formal: core — Bound the native mountinfo read before converting its bytes to UTF-8. | ledger_import_mounts::mount_bytes_allowed
#[cfg(target_os = "linux")]
fn mountinfo() -> Result<String> {
    use cma_runtime::ledger_import_mounts::{mount_byte_probe, mount_bytes_allowed};
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open("/proc/self/mountinfo")
        .map_err(|e| invalid_io("isolation.linux_mounts.open_mountinfo", e))?
        .take(mount_byte_probe())
        .read_to_end(&mut bytes)
        .map_err(|e| invalid_io("isolation.linux_mounts.read_mountinfo", e))?;
    if !mount_bytes_allowed(bytes.len()) {
        return Err(invalid_guard("isolation.linux_mounts.mountinfo_byte_bound"));
    }
    String::from_utf8(bytes).map_err(|_| invalid_guard("isolation.linux_mounts.mountinfo_utf8"))
}

// formal: core — Read statx and return its mount ID only when the Linux mask supplies it. | ledger_import_mounts::mount_id_supported
#[cfg(target_os = "linux")]
fn mount_id(directory: &Directory) -> Result<u64> {
    use cma_runtime::ledger_import_mounts::mount_id_supported;
    use std::os::fd::AsRawFd;
    let mut stat = std::mem::MaybeUninit::<libc::statx>::uninit();
    let result = unsafe {
        libc::statx(
            directory.0.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            libc::STATX_MNT_ID,
            stat.as_mut_ptr(),
        )
    };
    if result != 0 {
        return Err(invalid_io(
            "isolation.mount_id.statx",
            std::io::Error::last_os_error(),
        ));
    }
    let stat = unsafe { stat.assume_init() };
    if !mount_id_supported(stat.stx_mask, libc::STATX_MNT_ID) {
        return Err(invalid_guard("isolation.mount_id.supported"));
    }
    Ok(stat.stx_mnt_id)
}
// formal: core — Convert each checked proc escape and copy every ordinary byte before creating the native path. | ledger_import_mounts::mount_path_step
fn mount_path(value: &str) -> Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut bytes = Vec::new();
    let mut remaining = value.as_bytes();
    while !remaining.is_empty() {
        let (byte, consumed) = mount_path_step(remaining).ok_or_else(invalid)?;
        bytes.push(byte);
        remaining = &remaining[consumed..];
    }
    Ok(std::ffi::OsString::from_vec(bytes).into())
}

// formal: no decision — Project Linux device numbers with the libc major and minor interfaces.
#[cfg(target_os = "linux")]
fn device(dev: u64) -> (u32, u32) {
    (libc::major(dev), libc::minor(dev))
}

#[cfg(test)]
#[path = "isolation_mounts_tests.rs"]
mod tests;

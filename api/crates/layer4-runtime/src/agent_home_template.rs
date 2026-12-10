//! Provider-neutral immutable home template seeding for fresh Agent homes.
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use sha2::{Digest, Sha256};

use crate::failure::{Result, RuntimeError};

const DEFAULT_TEMPLATE_DIR: &str = "/usr/local/share/cma-agent-home-template";

static TEMPLATE_CACHE: OnceLock<Mutex<BTreeMap<(PathBuf, PathBuf), PathBuf>>> = OnceLock::new();

pub(crate) fn seed<V>(
    sandbox: &Path,
    staging: &Path,
    planned: &BTreeMap<PathBuf, V>,
) -> Result<()> {
    let cache_root = sandbox.join(".cma/.template-cache");
    seed_from_cached(
        Path::new(DEFAULT_TEMPLATE_DIR),
        Some(&cache_root),
        staging,
        planned,
    )
}

#[cfg(test)]
fn seed_from<V>(template: &Path, staging: &Path, planned: &BTreeMap<PathBuf, V>) -> Result<()> {
    seed_from_cached(template, None, staging, planned)
}

fn seed_from_cached<V>(
    template: &Path,
    cache_root: Option<&Path>,
    staging: &Path,
    planned: &BTreeMap<PathBuf, V>,
) -> Result<()> {
    let metadata = match fs::symlink_metadata(template) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(template_io("inspect agent home template")(error)),
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Ok(());
    }
    let cache_dir = cache_root.and_then(|root| ensure_skills_cache(template, root).ok().flatten());
    let mut entries = Vec::new();
    collect_dir(template, template, staging, planned, &mut entries)?;
    let materialize = |(relative, source, target): &(PathBuf, PathBuf, PathBuf)| -> Result<()> {
        if let Some(cache) = cache_dir.as_deref() {
            if is_hardlinkable(relative) {
                let cached = cache.join(relative);
                if fs::hard_link(&cached, target).is_ok() {
                    return Ok(());
                }
            }
        }
        copy_file(source, target)
    };
    if entries.len() <= 1 {
        for entry in &entries {
            materialize(entry)?;
        }
        return Ok(());
    }
    let workers = entries.len().min(4);
    let chunk_size = entries.len().div_ceil(workers);
    let materialize = &materialize;
    std::thread::scope(|scope| {
        let handles: Vec<_> = entries
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    for entry in chunk {
                        materialize(entry)?;
                    }
                    Ok::<(), RuntimeError>(())
                })
            })
            .collect();
        let mut first_err = None;
        for handle in handles {
            match handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) if first_err.is_none() => first_err = Some(error),
                Ok(Err(_)) => {}
                Err(_) if first_err.is_none() => {
                    first_err = Some(RuntimeError::unavailable(
                        "agent_home_io_failed",
                        "template copy worker panicked",
                    ));
                }
                Err(_) => {}
            }
        }
        match first_err {
            Some(error) => Err(error),
            None => Ok(()),
        }
    })
}

fn is_hardlinkable(relative: &Path) -> bool {
    if !relative.starts_with("skills") {
        return false;
    }
    let Some(name) = relative.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    !name.contains(".sqlite") && !name.ends_with(".db")
}

fn ensure_skills_cache(template: &Path, cache_root: &Path) -> io::Result<Option<PathBuf>> {
    let key = (template.to_path_buf(), cache_root.to_path_buf());
    let map = TEMPLATE_CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut guard = map.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(existing) = guard.get(&key) {
        if existing.join(".ready").is_file() {
            return Ok(Some(existing.clone()));
        }
    }
    let skills_root = template.join("skills");
    if !skills_root.is_dir() {
        return Ok(None);
    }
    let mut files = Vec::new();
    collect_cache_files(template, &skills_root, &mut files)?;
    if files.is_empty() {
        return Ok(None);
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let mut hasher = Sha256::new();
    for (relative, source) in &files {
        hasher.update(relative.as_os_str().as_encoded_bytes());
        hasher.update([0]);
        let bytes = fs::read(source)?;
        hasher.update(bytes);
        hasher.update([0]);
    }
    let fingerprint = format!("{:x}", hasher.finalize());
    let target = cache_root.join(&fingerprint[..16]);
    if !target.join(".ready").is_file() {
        fs::create_dir_all(cache_root)?;
        let temp = cache_root.join(format!(".tmp-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&temp)?;
        let build = (|| -> io::Result<()> {
            let mut open_files = Vec::with_capacity(files.len() + 1);
            let mut dirty_dirs = std::collections::BTreeSet::new();
            dirty_dirs.insert(temp.clone());
            for (relative, source) in &files {
                let destination = temp.join(relative);
                if let Some(parent) = destination.parent() {
                    fs::create_dir_all(parent)?;
                    dirty_dirs.insert(parent.to_path_buf());
                }
                let mut input = File::open(source)?;
                let mut output = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&destination)?;
                io::copy(&mut input, &mut output)?;
                open_files.push(output);
            }
            let ready = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(temp.join(".ready"))?;
            open_files.push(ready);
            let dirs: Vec<PathBuf> = dirty_dirs.into_iter().collect();
            crate::fs_durability::sync_files_and_dirs(&open_files, &dirs)?;
            if let Err(error) = crate::fs_durability::rename_noreplace(&temp, &target) {
                if !target.join(".ready").is_file() {
                    return Err(error);
                }
                let _ = fs::remove_dir_all(&temp);
            }
            Ok(())
        })();
        if let Err(error) = build {
            let _ = fs::remove_dir_all(&temp);
            return Err(error);
        }
    }
    guard.insert(key, target.clone());
    Ok(Some(target))
}

fn collect_cache_files(
    root: &Path,
    dir: &Path,
    files: &mut Vec<(PathBuf, PathBuf)>,
) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let source = entry.path();
        let Ok(relative) = source.strip_prefix(root) else {
            continue;
        };
        if file_type.is_dir() {
            collect_cache_files(root, &source, files)?;
        } else if file_type.is_file() && is_hardlinkable(relative) {
            files.push((relative.to_path_buf(), source));
        }
    }
    Ok(())
}

fn collect_dir<V>(
    root: &Path,
    source_dir: &Path,
    staging: &Path,
    planned: &BTreeMap<PathBuf, V>,
    entries: &mut Vec<(PathBuf, PathBuf, PathBuf)>,
) -> Result<()> {
    for entry in fs::read_dir(source_dir).map_err(template_io("read agent home template"))? {
        let entry = entry.map_err(template_io("read agent home template entry"))?;
        let file_type = entry
            .file_type()
            .map_err(template_io("inspect agent home template entry"))?;
        if file_type.is_symlink() {
            continue;
        }
        let source = entry.path();
        let relative = source.strip_prefix(root).map_err(|_| {
            RuntimeError::rejected("agent_home_invalid", "template path escaped root")
        })?;
        if planned.contains_key(relative)
            || relative
                .ancestors()
                .skip(1)
                .filter(|ancestor| !ancestor.as_os_str().is_empty())
                .any(|ancestor| planned.contains_key(ancestor))
        {
            continue;
        }
        let target = staging.join(relative);
        if file_type.is_dir() {
            if let Err(error) = fs::create_dir(&target) {
                if error.kind() != io::ErrorKind::AlreadyExists {
                    return Err(template_io("create seeded agent home directory")(error));
                }
            }
            collect_dir(root, &source, staging, planned, entries)?;
        } else if file_type.is_file() {
            entries.push((relative.to_path_buf(), source, target));
        }
    }
    Ok(())
}

fn copy_file(source: &Path, target: &Path) -> Result<()> {
    let mut input = File::open(source).map_err(template_io("open agent home template file"))?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(template_io("create seeded agent home file"))?;
    io::copy(&mut input, &mut output).map_err(template_io("copy agent home template file"))?;
    Ok(())
}

fn template_io(operation: &'static str) -> impl FnOnce(io::Error) -> RuntimeError + Copy {
    move |error| RuntimeError::unavailable("agent_home_io_failed", format!("{operation}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt as _;

    #[test]
    fn seeds_non_conflicting_template_files_and_skips_planned_entries() {
        let root =
            std::env::temp_dir().join(format!("cma-agent-home-template-{}", uuid::Uuid::new_v4()));
        let template = root.join("template");
        let staging = root.join("staging");
        fs::create_dir_all(template.join("skills/.system")).unwrap();
        fs::create_dir_all(&staging).unwrap();
        fs::write(template.join("seed.db"), b"migrated").unwrap();
        fs::write(template.join("config.toml"), b"template-config").unwrap();
        fs::write(template.join("skills/.system/marker"), b"v1").unwrap();

        let planned = BTreeMap::from([
            (PathBuf::from("config.toml"), ()),
            (PathBuf::from("skills/nyxid"), ()),
        ]);
        seed_from(&template, &staging, &planned).unwrap();

        assert_eq!(fs::read(staging.join("seed.db")).unwrap(), b"migrated");
        assert_eq!(
            fs::read(staging.join("skills/.system/marker")).unwrap(),
            b"v1"
        );
        assert!(!staging.join("config.toml").exists());
        seed_from(&root.join("absent"), &staging, &planned).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cached_seed_hardlinks_skills_and_copies_sqlite_files() {
        let root =
            std::env::temp_dir().join(format!("cma-agent-home-cache-{}", uuid::Uuid::new_v4()));
        let template = root.join("template");
        let cache = root.join("cache");
        let staging_a = root.join("staging-a");
        let staging_b = root.join("staging-b");
        fs::create_dir_all(template.join("skills/.system")).unwrap();
        fs::create_dir_all(&staging_a).unwrap();
        fs::create_dir_all(&staging_b).unwrap();
        fs::write(template.join("state_5.sqlite"), b"db").unwrap();
        fs::write(template.join("skills/.system/guide.md"), b"skill").unwrap();

        let planned: BTreeMap<PathBuf, ()> = BTreeMap::new();
        seed_from_cached(&template, Some(&cache), &staging_a, &planned).unwrap();
        seed_from_cached(&template, Some(&cache), &staging_b, &planned).unwrap();

        let skill_a = fs::metadata(staging_a.join("skills/.system/guide.md")).unwrap();
        let skill_b = fs::metadata(staging_b.join("skills/.system/guide.md")).unwrap();
        assert_eq!(skill_a.ino(), skill_b.ino());

        let db_a = fs::metadata(staging_a.join("state_5.sqlite")).unwrap();
        let db_b = fs::metadata(staging_b.join("state_5.sqlite")).unwrap();
        assert_ne!(db_a.ino(), db_b.ino());
        fs::remove_dir_all(&root).unwrap();
    }
}

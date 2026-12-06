//! Provider-neutral immutable home template seeding for fresh Agent homes.
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use crate::failure::{Result, RuntimeError};

const DEFAULT_TEMPLATE_DIR: &str = "/usr/local/share/cma-agent-home-template";

pub(crate) fn seed<V>(staging: &Path, planned: &BTreeMap<PathBuf, V>) -> Result<()> {
    seed_from(Path::new(DEFAULT_TEMPLATE_DIR), staging, planned)
}

fn seed_from<V>(template: &Path, staging: &Path, planned: &BTreeMap<PathBuf, V>) -> Result<()> {
    let metadata = match fs::symlink_metadata(template) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(template_io("inspect agent home template")(error)),
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Ok(());
    }
    let mut copies = Vec::new();
    collect_dir(template, template, staging, planned, &mut copies)?;
    if copies.len() <= 1 {
        for (source, target) in &copies {
            copy_file(source, target)?;
        }
        return Ok(());
    }
    let workers = copies.len().min(4);
    let chunk_size = copies.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let handles: Vec<_> = copies
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    for (source, target) in chunk {
                        copy_file(source, target)?;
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

fn collect_dir<V>(
    root: &Path,
    source_dir: &Path,
    staging: &Path,
    planned: &BTreeMap<PathBuf, V>,
    copies: &mut Vec<(PathBuf, PathBuf)>,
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
            collect_dir(root, &source, staging, planned, copies)?;
        } else if file_type.is_file() {
            copies.push((source, target));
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
}

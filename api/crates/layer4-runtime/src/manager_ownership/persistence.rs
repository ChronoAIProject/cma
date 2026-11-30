use super::*;
use std::path::Path;

pub(super) fn load(path: &Path, agent: &str) -> Result<Record> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Record {
                version: 1,
                ..Record::default()
            })
        }
        Err(_) => return Err(corrupt()),
    };
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 4_096 {
        return Err(corrupt());
    }
    let mut record: Record = serde_json::from_slice(&std::fs::read(path).map_err(|_| corrupt())?)
        .map_err(|_| corrupt())?;
    if record.version != 1
        || record
            .owner
            .as_ref()
            .is_none_or(|owner| owner.agent_id != agent || owner.validate().is_err())
    {
        return Err(corrupt());
    }
    // A retired epoch from an older receiver still supplies the watermark.
    record.required = true;
    Ok(record)
}

pub(super) fn save(path: &Path, record: &Record) -> Result<()> {
    use std::io::Write;
    let parent = path.parent().ok_or_else(corrupt)?;
    crate::fs_durability::create_dir_all(parent).map_err(|_| corrupt())?;
    let metadata = std::fs::symlink_metadata(parent).map_err(|_| corrupt())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(corrupt());
    }
    // The ownership gate serializes publication for this record. A previous
    // process may have stopped while writing its unpublished copy.
    let temporary = path.with_extension("json.staging");
    remove_staging(&temporary)?;
    let result = (|| {
        let bytes = serde_json::to_vec(record).map_err(|_| corrupt())?;
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary).map_err(|_| corrupt())?;
        file.write_all(&bytes).map_err(|_| corrupt())?;
        file.sync_all().map_err(|_| corrupt())?;
        crate::fs_durability::rename(&temporary, path).map_err(|_| corrupt())
    })();
    if result.is_err() {
        if let Err(cleanup) = remove_staging(&temporary) {
            tracing::warn!(error = %cleanup, "could not clear owner record staging");
        }
    }
    result
}

fn remove_staging(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(corrupt()),
    }
}

fn corrupt() -> RuntimeError {
    RuntimeError::unavailable(
        "manager_ownership_record_invalid",
        "Agent Manager authority record could not be read or persisted safely",
    )
}

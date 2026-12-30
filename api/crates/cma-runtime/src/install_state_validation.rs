use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use cma_runtime::admission::{install_receipt_identity, install_record_identity};
use cma_runtime::enforcement;
use sha2::{Digest, Sha256};

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::install::{InheritedInstallProof, InstallCompletion, InstallIntent};
use crate::install_state::{state_io, validate_request, InstallRecord, RECORD_VERSION};
use crate::paths::path_is_directory;

const MAX_STATE_BYTES: u64 = 2 * 1024 * 1024;
const STAGING_DIRECTORY: &str = ".install-publication";

// formal: blocked — Project decoded state variants and validate the marked install record. | install_record_identity_contract
pub(crate) fn validate_record(config: &RuntimeConfig, record: &InstallRecord) -> Result<()> {
    let (version, sandbox_id) = record.identity();
    if !install_record_identity(
        (version, sandbox_id.as_bytes()),
        (RECORD_VERSION, config.sandbox_id.as_bytes()),
    ) {
        return Err(invalid(
            "installation state version or sandbox identity does not match this runtime",
        ));
    }
    match record {
        InstallRecord::Started { request, .. } | InstallRecord::Indeterminate { request, .. } => {
            validate_request(request).map_err(|_| invalid("stored install request is invalid"))
        }
        InstallRecord::Completed {
            request, receipt, ..
        } if validate_request(request).is_ok() && valid_receipt(request, receipt) => Ok(()),
        InstallRecord::Completed { .. } => Err(invalid(
            "completed installation state contains an invalid receipt",
        )),
        InstallRecord::Failed {
            request,
            code,
            detail,
            retryable,
            ..
        } if validate_request(request).is_ok() && valid_failure(code, detail, *retryable) => Ok(()),
        InstallRecord::Failed { .. } => Err(invalid(
            "installation state contains an invalid terminal failure",
        )),
        InstallRecord::Inherited { receipt, .. } if valid_bootstrap_receipt(receipt) => Ok(()),
        InstallRecord::Inherited { .. } => Err(invalid(
            "inherited installation state contains an invalid bootstrap receipt",
        )),
    }
}

// formal: blocked — Read Unicode spelling facts and digest fields from the stored receipt. | bootstrap_receipt_contract
fn valid_bootstrap_receipt(receipt: &InheritedInstallProof) -> bool {
    enforcement::bootstrap_receipt_valid(
        receipt.operation_id.len(),
        receipt.operation_id.trim().is_empty(),
        receipt.operation_id.chars().any(char::is_control),
        receipt.request_sha256.as_bytes(),
        receipt.restore_request_sha256.as_bytes(),
        receipt.installation_inherited,
    )
}

// formal: blocked — Compare the durable request identity and pass every receipt to the per-command rule. | command_receipt_contract
fn valid_receipt(request: &InstallIntent, receipt: &InstallCompletion) -> bool {
    install_receipt_identity(
        (
            receipt.operation_id.as_bytes(),
            receipt.request_sha256.as_bytes(),
            receipt.commands.len(),
        ),
        (
            request.operation_id.as_bytes(),
            request.request_sha256.as_bytes(),
            request.commands.len(),
        ),
    ) && receipt.commands.iter().enumerate().all(|(index, receipt)| {
        enforcement::valid_command_receipt(
            index,
            receipt.index,
            receipt.exit_code,
            receipt.stdout_sha256.as_bytes(),
            receipt.stderr_sha256.as_bytes(),
        )
    })
}

// formal: blocked — Project the stored error into the terminal failure rule. | terminal_failure_contract
fn valid_failure(code: &str, detail: &str, retryable: bool) -> bool {
    enforcement::terminal_install_failure(code.as_bytes(), detail, retryable)
}

fn invalid(detail: impl Into<String>) -> RuntimeError {
    RuntimeError::rejected("install_state_invalid", detail)
}

pub(crate) fn read_record(path: &Path) -> Result<InstallRecord> {
    serde_json::from_slice(&read_state_file(path)?).map_err(|error| invalid(error.to_string()))
}

pub(crate) fn read_state_file(path: &Path) -> Result<Vec<u8>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options
        .open(path)
        .map_err(|error| state_io("open installation state", error))?;
    read_state_bytes(&mut file)
}

fn read_state_bytes(file: &mut File) -> Result<Vec<u8>> {
    let metadata = file
        .metadata()
        .map_err(|error| state_io("inspect installation state handle", error))?;
    if !metadata.is_file() || metadata.len() > MAX_STATE_BYTES {
        return Err(invalid("installation state is not a bounded regular file"));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    file.take(MAX_STATE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| state_io("read installation state", error))?;
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(invalid("installation state exceeds its size bound"));
    }
    Ok(bytes)
}

pub(crate) fn stage_record(config: &RuntimeConfig, record: &InstallRecord) -> Result<PathBuf> {
    let bytes = serde_json::to_vec(record).map_err(|error| invalid(error.to_string()))?;
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(invalid("installation state exceeds its size bound"));
    }
    let key = Sha256::digest(&bytes);
    // The journal only enumerates names that may carry durable authority.
    let staging = config.checkpoint_root.join(STAGING_DIRECTORY);
    crate::fs_durability::create_dir_all(&staging)
        .map_err(|error| state_io("create installation publication directory", error))?;
    if !path_is_directory(&staging) {
        return Err(invalid(
            "installation publication path is not a real directory",
        ));
    }
    let path = staging.join(format!("{key:x}.partial"));
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options
        .open(&path)
        .map_err(|error| state_io("open unpublished installation state", error))?;
    file.lock()
        .map_err(|error| state_io("lock unpublished installation state", error))?;
    let staged = read_state_bytes(&mut file)?;
    if !bytes.starts_with(&staged) {
        return Err(invalid(
            "unpublished installation state has conflicting bytes",
        ));
    }
    file.seek(SeekFrom::End(0))
        .and_then(|_| file.write_all(&bytes[staged.len()..]))
        .and_then(|_| file.sync_all())
        .map_err(|error| state_io("write installation state", error))?;
    Ok(path)
}

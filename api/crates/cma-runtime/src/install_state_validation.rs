use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use cma_runtime::admission::{
    install_record_identity, install_record_refusal, setup_receipts, InstallCorruption,
    SetupCommand,
};
use cma_runtime::enforcement;
use cma_runtime::install_replay_plan::install_directory_allowed;
use cma_runtime::install_state_rules::{
    install_byte_bound, install_file_bound, install_staged_suffix, MAX_STATE_BYTES,
};
use sha2::{Digest, Sha256};

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::install::{InheritedInstallProof, InstallCompletion, InstallIntent};
use crate::install_state::{state_io, validate_request, InstallRecord, RECORD_VERSION};

const STAGING_DIRECTORY: &str = ".install-publication";

// formal: blocked — Dispatch Serde InstallRecord variants and RuntimeError mappings around the checked identity and payload rules. | install_record_identity_contract
pub(crate) fn validate_record(config: &RuntimeConfig, record: &InstallRecord) -> Result<()> {
    let (version, sandbox_id) = record.identity();
    let identity = install_record_identity(
        (version, sandbox_id.as_bytes()),
        (RECORD_VERSION, config.sandbox_id.as_bytes()),
    );
    let request_ok = identity
        && record
            .install_request()
            .is_some_and(|request| validate_request(request).is_ok());
    let (receipt_ok, failure_ok) = match record {
        InstallRecord::Completed {
            request, receipt, ..
        } => (request_ok && valid_receipt(request, receipt), false),
        InstallRecord::Failed {
            code,
            detail,
            retryable,
            ..
        } => (
            false,
            request_ok
                && enforcement::terminal_install_failure(code.as_bytes(), detail, *retryable),
        ),
        InstallRecord::Inherited { receipt, .. } => {
            (identity && valid_bootstrap_receipt(receipt), false)
        }
        _ => (false, false),
    };
    match install_record_refusal(identity, record.phase(), request_ok, receipt_ok, failure_ok) {
        None => Ok(()),
        Some(refusal) => Err(invalid(match refusal {
            InstallCorruption::Identity => {
                "installation state version or sandbox identity does not match this runtime"
            }
            InstallCorruption::Request => "stored install request is invalid",
            InstallCorruption::Receipt => {
                "completed installation state contains an invalid receipt"
            }
            InstallCorruption::Failure => "installation state contains an invalid terminal failure",
            InstallCorruption::Inherited => {
                "inherited installation state contains an invalid bootstrap receipt"
            }
        })),
    }
}

// formal: blocked — Project a Serde install receipt and std Unicode trim and control facts into the checked bootstrap rule. | bootstrap_receipt_contract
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

// formal: core — Project the receipt's complete ordered command list into the checked identity and command rule. | admission::setup_receipts
fn valid_receipt(request: &InstallIntent, receipt: &InstallCompletion) -> bool {
    let commands = command_views(receipt);
    setup_receipts(
        (
            receipt.operation_id.as_bytes(),
            receipt.request_sha256.as_bytes(),
            b"",
        ),
        (
            request.operation_id.as_bytes(),
            request.request_sha256.as_bytes(),
            b"",
        ),
        request.commands.len(),
        &commands,
    )
}

// formal: no decision — Borrow each decoded command receipt field in stored order.
pub(crate) fn command_views(receipt: &InstallCompletion) -> Vec<SetupCommand<'_>> {
    receipt
        .commands
        .iter()
        .map(|row| SetupCommand {
            index: row.index,
            exit_code: row.exit_code,
            stdout: row.stdout_sha256.as_bytes(),
            stderr: row.stderr_sha256.as_bytes(),
        })
        .collect()
}

// formal: no decision — Construct the fixed invalid installation error with its supplied detail.
fn invalid(detail: impl Into<String>) -> RuntimeError {
    RuntimeError::rejected("install_state_invalid", detail)
}

// formal: core — Decode the journal bytes read through the checked bounds. | read_state_bytes
pub(crate) fn read_record(path: &Path) -> Result<InstallRecord> {
    serde_json::from_slice(&read_state_file(path)?).map_err(|error| invalid(error.to_string()))
}

// formal: core — Open the filesystem entry without following symlinks and read it through the checked bounds. | read_state_bytes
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

// formal: core — Apply the checked metadata and byte bounds around the filesystem read. | install_file_bound
fn read_state_bytes(file: &mut File) -> Result<Vec<u8>> {
    let metadata = file
        .metadata()
        .map_err(|error| state_io("inspect installation state handle", error))?;
    if !install_file_bound(metadata.is_file(), metadata.len()) {
        return Err(invalid("installation state is not a bounded regular file"));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    file.take(MAX_STATE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| state_io("read installation state", error))?;
    if !install_byte_bound(bytes.len() as u64) {
        return Err(invalid("installation state exceeds its size bound"));
    }
    Ok(bytes)
}

// formal: core — Validate the observed staging directory and resume the checked byte suffix. | install_staged_suffix
pub(crate) fn stage_record(config: &RuntimeConfig, record: &InstallRecord) -> Result<PathBuf> {
    let bytes = serde_json::to_vec(record).map_err(|error| invalid(error.to_string()))?;
    if !install_byte_bound(bytes.len() as u64) {
        return Err(invalid("installation state exceeds its size bound"));
    }
    let key = Sha256::digest(&bytes);
    // The journal only enumerates names that may carry durable authority.
    let staging = config.checkpoint_root.join(STAGING_DIRECTORY);
    crate::fs_durability::create_dir_all(&staging)
        .map_err(|error| state_io("create installation publication directory", error))?;
    let observed = std::fs::symlink_metadata(&staging)
        .ok()
        .map(|metadata| (metadata.is_dir(), metadata.file_type().is_symlink()));
    if !install_directory_allowed(observed) {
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
    let offset = install_staged_suffix(&bytes, &staged)
        .ok_or_else(|| invalid("unpublished installation state has conflicting bytes"))?;
    file.seek(SeekFrom::End(0))
        .and_then(|_| file.write_all(&bytes[offset..]))
        .and_then(|_| file.sync_all())
        .map_err(|error| state_io("write installation state", error))?;
    Ok(path)
}

#[cfg(test)]
mod receipt_tests {
    use super::*;
    use cma_runtime_wire::runtime::CommandReceipt;

    #[test]
    fn completed_installation_validates_the_last_command_and_exact_request() {
        let request = InstallIntent {
            operation_id: "install".into(),
            request_sha256: "b".repeat(64),
            commands: vec!["first".into(), "second".into()],
            timeout_seconds: 5,
            total_timeout_seconds: 10,
            output_limit_bytes: 32,
        };
        let command = |index| CommandReceipt {
            index,
            exit_code: 0,
            stdout_sha256: "a".repeat(64),
            stderr_sha256: "c".repeat(64),
        };
        let mut receipt = InstallCompletion {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            commands: vec![command(0), command(1)],
        };
        assert!(valid_receipt(&request, &receipt));
        receipt.commands[1].index = 0;
        assert!(!valid_receipt(&request, &receipt));
        receipt.commands[1] = command(1);
        receipt.commands[1].exit_code = 1;
        assert!(!valid_receipt(&request, &receipt));
        receipt.commands[1] = command(1);
        receipt.commands[1].stderr_sha256 = "C".repeat(64);
        assert!(!valid_receipt(&request, &receipt));
        receipt.commands[1] = command(1);
        receipt.operation_id.push('x');
        assert!(!valid_receipt(&request, &receipt));
    }
}

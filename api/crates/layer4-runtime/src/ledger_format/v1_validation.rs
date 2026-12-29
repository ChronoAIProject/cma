// Historical install records use the original field and digest encodings.
use cma_runtime_wire::runtime::CommandReceipt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::v1_reader::{validate_request, InstallRecord, RECORD_VERSION};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::mutation_journal::{Operation, Subject};

pub(crate) fn historical_agent_operation(subject: Subject) -> Operation {
    let (agent_id, action, prefix): (_, _, &[u8]) = match &subject {
        Subject::CloseAgent { agent_id } => (agent_id, "close", b"chrono.agent.close.request.v1\0"),
        Subject::RemoveAgentHome { agent_id } => (
            agent_id,
            "home:remove",
            b"chrono.agent.home.remove.request.v1\0",
        ),
        _ => panic!("historical fixture requires a close or home removal"),
    };
    let mut digest = Sha256::new();
    digest.update(prefix);
    digest.update(u64::try_from(agent_id.len()).unwrap().to_be_bytes());
    digest.update(agent_id.as_bytes());
    let request_sha256 = format!("{:x}", digest.finalize());
    Operation {
        operation_id: format!("agent:{agent_id}:{action}:v1"),
        payload_sha256: request_sha256.clone(),
        request_sha256,
        subject,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HistoricalInstallRequest {
    pub(super) operation_id: String,
    pub(super) request_sha256: String,
    #[serde(default)]
    pub(super) commands: Vec<String>,
    #[serde(rename = "timeout_s")]
    pub(super) timeout_seconds: u64,
    #[serde(rename = "total_timeout_s")]
    pub(super) total_timeout_seconds: u64,
    #[serde(rename = "output_limit")]
    pub(super) output_limit_bytes: u32,
}

impl HistoricalInstallRequest {
    fn digest(&self) -> String {
        let mut digest = Sha256::new();
        digest.update(b"chrono.install.request.v2\0");
        digest.update(self.timeout_seconds.to_be_bytes());
        digest.update(self.total_timeout_seconds.to_be_bytes());
        digest.update(self.output_limit_bytes.to_be_bytes());
        digest.update(
            u32::try_from(self.commands.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        );
        for command in &self.commands {
            digest.update(
                u32::try_from(command.len())
                    .unwrap_or(u32::MAX)
                    .to_be_bytes(),
            );
            digest.update(command.as_bytes());
        }
        format!("{:x}", digest.finalize())
    }

    pub(super) fn has_valid_sha256(&self) -> bool {
        self.request_sha256 == self.digest()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HistoricalInstallReceipt {
    operation_id: String,
    request_sha256: String,
    #[serde(default)]
    commands: Vec<CommandReceipt>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HistoricalRestoreReceipt {
    operation_id: String,
    request_sha256: String,
    restore_request_sha256: String,
    installation_inherited: bool,
}

pub(crate) fn write_started_fixture(
    config: &RuntimeConfig,
    operation_id: &str,
) -> serde_json::Value {
    let mut request = HistoricalInstallRequest {
        operation_id: operation_id.into(),
        request_sha256: String::new(),
        commands: Vec::new(),
        timeout_seconds: 5,
        total_timeout_seconds: 10,
        output_limit_bytes: 1_024,
    };
    request.request_sha256 = request.digest();
    let record = InstallRecord::started(config, &request);
    validate_record(config, &record).unwrap();
    let directory = config.checkpoint_root.join("runtime-state");
    super::io::make_directory(&directory).unwrap();
    super::io::create(
        &directory.join("install-v2.json"),
        &serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
    serde_json::to_value(record).unwrap()
}

pub(crate) fn validate_record(config: &RuntimeConfig, record: &InstallRecord) -> Result<()> {
    let (version, sandbox_id) = record.identity();
    if version != RECORD_VERSION || sandbox_id != config.sandbox_id {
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

fn valid_bootstrap_receipt(receipt: &HistoricalRestoreReceipt) -> bool {
    !receipt.operation_id.trim().is_empty()
        && receipt.operation_id.len() <= 256
        && !receipt.operation_id.chars().any(char::is_control)
        && lower_sha256(&receipt.request_sha256)
        && lower_sha256(&receipt.restore_request_sha256)
        && receipt.installation_inherited
}

fn valid_receipt(request: &HistoricalInstallRequest, receipt: &HistoricalInstallReceipt) -> bool {
    receipt.operation_id == request.operation_id
        && receipt.request_sha256 == request.request_sha256
        && receipt.commands.len() == request.commands.len()
        && receipt.commands.iter().enumerate().all(|(index, receipt)| {
            receipt.index == u32::try_from(index).unwrap_or(u32::MAX)
                && receipt.exit_code == 0
                && lower_sha256(&receipt.stdout_sha256)
                && lower_sha256(&receipt.stderr_sha256)
        })
}

fn valid_failure(code: &str, detail: &str, retryable: bool) -> bool {
    !retryable
        && !code.is_empty()
        && code.len() <= 128
        && code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        && !detail.is_empty()
        && detail.chars().count() <= 1_024
        && detail
            .chars()
            .all(|character| !character.is_control() || matches!(character, '\n' | '\t'))
}

fn lower_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn invalid(detail: impl Into<String>) -> RuntimeError {
    RuntimeError::rejected("install_state_invalid", detail)
}

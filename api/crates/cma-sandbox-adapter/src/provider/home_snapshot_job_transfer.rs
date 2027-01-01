use std::{future::Future, time::Duration};

use k8s_openapi::api::core::v1::Pod;
use kube::{
    api::{AttachParams, AttachedProcess},
    Api,
};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::mpsc;

use super::home_export_transfer_policy::{
    export_archive_advance, export_archive_digest_matches, export_archive_eof,
    export_archive_identity_matches, export_archive_size_matches, export_exec_succeeded,
    export_read_limit, export_receipt_fits, ExportArchiveIdentity,
};
use super::home_snapshot_job_manifest::OUTPUT;

const MAX_RECEIPT_BYTES: u64 = 256 * 1024;
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(1_800);
// Positional arguments keep paths and identities out of shell source. The
// downward-API UID closes the GET/exec race if a same-named Pod was replaced.
const READ_FILE: &str =
    "[ \"$CMA_EXPORT_POD_UID\" = \"$1\" ] || exit 75; exec /usr/bin/head -c \"$3\" -- \"$2\"";

pub struct ExportPodReference<'a> {
    pub name: &'a str,
    pub uid: &'a str,
}

pub struct ExportArchiveUpload<E> {
    pub object_reference: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub chunks: mpsc::Receiver<Result<Vec<u8>, E>>,
}

pub struct ExportArchiveAcknowledgement {
    pub object_reference: String,
    pub sha256: String,
    pub size_bytes: u64,
}

pub struct ExportTransferErrors<E> {
    pub invalid: fn() -> E,
    pub unavailable: fn() -> E,
}

// formal: core — Keep the bounded attempt, three fresh observations and exact upload acknowledgement. | provider::home_export_transfer_policy::export_receipt_fits
pub async fn upload_snapshot_archive<R, E, Ready, Upload>(
    pods: &Api<Pod>,
    pod: ExportPodReference<'_>,
    verify_ready: impl Fn() -> Ready,
    decode_receipt: impl FnOnce(&[u8]) -> Result<R, E>,
    archive_identity: impl for<'a> FnOnce(&'a R) -> ExportArchiveIdentity<'a>,
    upload: impl FnOnce(ExportArchiveUpload<E>) -> Upload,
    errors: ExportTransferErrors<E>,
) -> Result<R, E>
where
    E: Clone,
    Ready: Future<Output = Result<(), E>>,
    Upload: Future<Output = Result<ExportArchiveAcknowledgement, E>>,
{
    tokio::time::timeout(TRANSFER_TIMEOUT, async {
        verify_ready().await?;
        let mut process = read_file(
            pods,
            &pod,
            &format!("{OUTPUT}/export.json"),
            MAX_RECEIPT_BYTES,
            &errors,
        )
        .await?;
        let mut bytes = Vec::new();
        process
            .stdout()
            .ok_or_else(|| (errors.unavailable)())?
            .take(MAX_RECEIPT_BYTES + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| (errors.unavailable)())?;
        if !export_receipt_fits(bytes.len() as u64, MAX_RECEIPT_BYTES) {
            return Err((errors.invalid)());
        }
        successful(process, &errors).await?;
        let receipt = decode_receipt(&bytes)?;
        verify_ready().await?;
        let expected = archive_identity(&receipt);
        let mut process = read_file(
            pods,
            &pod,
            &format!("{OUTPUT}/{}", expected.object_reference),
            expected.size_bytes,
            &errors,
        )
        .await?;
        let reader = process.stdout().ok_or_else(|| (errors.unavailable)())?;
        let (send, chunks) = mpsc::channel(4);
        let archive = ExportArchiveUpload {
            object_reference: expected.object_reference.to_owned(),
            sha256: expected.sha256.to_owned(),
            size_bytes: expected.size_bytes,
            chunks,
        };
        let transfer = async {
            let result = async {
                pump(reader, &send, expected, &errors).await?;
                successful(process, &errors).await?;
                verify_ready().await
            }
            .await;
            if let Err(error) = &result {
                let _ = send.send(Err(error.clone())).await;
            }
            // EOF is published only after full bytes, remote success and exact Pod
            // identity are proved. A failed read cannot look like a complete upload.
            drop(send);
            result
        };
        let (transferred, uploaded) = tokio::join!(transfer, upload(archive));
        transferred?;
        let uploaded = uploaded?;
        if !export_archive_identity_matches(
            expected,
            ExportArchiveIdentity {
                object_reference: &uploaded.object_reference,
                sha256: &uploaded.sha256,
                size_bytes: uploaded.size_bytes,
            },
        ) {
            return Err((errors.invalid)());
        }
        Ok(receipt)
    })
    .await
    .map_err(|_| (errors.unavailable)())?
}

// formal: core — Pass the checked bound, original Pod name and UID to kube exec. | provider::home_export_transfer_policy::export_read_limit
async fn read_file<E>(
    pods: &Api<Pod>,
    pod: &ExportPodReference<'_>,
    path: &str,
    maximum: u64,
    errors: &ExportTransferErrors<E>,
) -> Result<AttachedProcess, E> {
    let limit = export_read_limit(maximum)
        .ok_or_else(|| (errors.invalid)())?
        .to_string();
    let mut attach = AttachParams::default()
        .container("transfer")
        .stdin(false)
        .stdout(true)
        .stderr(false)
        .tty(false);
    attach.max_stdout_buf_size = Some(64 * 1024);
    pods.exec(
        pod.name,
        [
            "/bin/sh",
            "-c",
            READ_FILE,
            "cma-export-read",
            pod.uid,
            path,
            &limit,
        ],
        &attach,
    )
    .await
    .map_err(|_| (errors.unavailable)())
}

// formal: core — Require a completed kube process and the observed exact status. | provider::home_export_transfer_policy::export_exec_succeeded
async fn successful<E>(
    mut process: AttachedProcess,
    errors: &ExportTransferErrors<E>,
) -> Result<(), E> {
    let status = process
        .take_status()
        .ok_or_else(|| (errors.unavailable)())?;
    let (status, joined) = tokio::join!(status, process.join());
    joined.map_err(|_| (errors.unavailable)())?;
    let status = status.as_ref().and_then(|status| status.status.as_deref());
    if !export_exec_succeeded(status) {
        return Err((errors.unavailable)());
    }
    Ok(())
}

// formal: core — Check each actual read count before forwarding a chunk, then verify exact byte count and digest at EOF. | provider::home_export_transfer_policy::export_archive_advance
async fn pump<E>(
    mut reader: impl AsyncRead + Unpin,
    send: &mpsc::Sender<Result<Vec<u8>, E>>,
    expected: ExportArchiveIdentity<'_>,
    errors: &ExportTransferErrors<E>,
) -> Result<(), E> {
    let mut digest = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let count = reader
            .read(&mut buffer)
            .await
            .map_err(|_| (errors.unavailable)())?;
        if export_archive_eof(count) {
            break;
        }
        size = export_archive_advance(size, count as u64, expected.size_bytes)
            .ok_or_else(|| (errors.invalid)())?;
        digest.update(&buffer[..count]);
        send.send(Ok(buffer[..count].to_vec()))
            .await
            .map_err(|_| (errors.unavailable)())?;
    }
    if !export_archive_size_matches(size, expected.size_bytes) {
        return Err((errors.invalid)());
    }
    if !export_archive_digest_matches(&format!("{:x}", digest.finalize()), expected.sha256) {
        return Err((errors.invalid)());
    }
    Ok(())
}

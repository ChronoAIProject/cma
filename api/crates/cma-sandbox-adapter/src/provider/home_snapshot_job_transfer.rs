use std::time::Duration;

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

#[async_trait::async_trait]
pub trait ExportArchivePort: Send + Sync {
    type Error: Clone + Send + Sync;
    type Receipt: Send + Sync;

    async fn verify_ready(&self) -> Result<(), Self::Error>;
    fn decode_receipt(&self, bytes: &[u8]) -> Result<Self::Receipt, Self::Error>;
    fn archive_identity<'a>(&self, receipt: &'a Self::Receipt) -> ExportArchiveIdentity<'a>;
    async fn upload(
        &self,
        upload: ExportArchiveUpload<Self::Error>,
    ) -> Result<ExportArchiveAcknowledgement, Self::Error>;
    fn invalid(&self) -> Self::Error;
    fn unavailable(&self) -> Self::Error;
}

// formal: core — Drive one bounded attempt and map a Tokio deadline to the original transport outcome. | provider::home_snapshot_job_transfer::upload_bounded
pub async fn upload_snapshot_archive<P: ExportArchivePort>(
    pods: &Api<Pod>,
    pod: ExportPodReference<'_>,
    port: &P,
) -> Result<P::Receipt, P::Error> {
    tokio::time::timeout(TRANSFER_TIMEOUT, upload_bounded(pods, &pod, port))
        .await
        .map_err(|_| port.unavailable())?
}

// formal: core — Bound the observed receipt bytes and require an exact acknowledgement of the submitted object. | provider::home_export_transfer_policy::export_receipt_fits
async fn upload_bounded<P: ExportArchivePort>(
    pods: &Api<Pod>,
    pod: &ExportPodReference<'_>,
    port: &P,
) -> Result<P::Receipt, P::Error> {
    port.verify_ready().await?;
    let mut process = read_file(
        pods,
        pod,
        &format!("{OUTPUT}/export.json"),
        MAX_RECEIPT_BYTES,
        port,
    )
    .await?;
    let mut bytes = Vec::new();
    process
        .stdout()
        .ok_or_else(|| port.unavailable())?
        .take(MAX_RECEIPT_BYTES + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| port.unavailable())?;
    if !export_receipt_fits(bytes.len() as u64, MAX_RECEIPT_BYTES) {
        return Err(port.invalid());
    }
    successful(process, port).await?;
    let receipt = port.decode_receipt(&bytes)?;
    port.verify_ready().await?;
    let expected = port.archive_identity(&receipt);
    let mut process = read_file(
        pods,
        pod,
        &format!("{OUTPUT}/{}", expected.object_reference),
        expected.size_bytes,
        port,
    )
    .await?;
    let reader = process.stdout().ok_or_else(|| port.unavailable())?;
    let (send, chunks) = mpsc::channel(4);
    let archive = ExportArchiveUpload {
        object_reference: expected.object_reference.to_owned(),
        sha256: expected.sha256.to_owned(),
        size_bytes: expected.size_bytes,
        chunks,
    };
    let transfer = async {
        let result = async {
            pump(reader, &send, expected, port).await?;
            successful(process, port).await?;
            port.verify_ready().await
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
    let (transferred, uploaded) = tokio::join!(transfer, port.upload(archive));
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
        return Err(port.invalid());
    }
    Ok(receipt)
}

// formal: core — Pass the checked bound, original Pod name and UID to kube exec. | provider::home_export_transfer_policy::export_read_limit
async fn read_file<P: ExportArchivePort>(
    pods: &Api<Pod>,
    pod: &ExportPodReference<'_>,
    path: &str,
    maximum: u64,
    port: &P,
) -> Result<AttachedProcess, P::Error> {
    let limit = export_read_limit(maximum)
        .ok_or_else(|| port.invalid())?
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
    .map_err(|_| port.unavailable())
}

// formal: core — Require a completed kube process and the observed exact status. | provider::home_export_transfer_policy::export_exec_succeeded
async fn successful<P: ExportArchivePort>(
    mut process: AttachedProcess,
    port: &P,
) -> Result<(), P::Error> {
    let status = process.take_status().ok_or_else(|| port.unavailable())?;
    let (status, joined) = tokio::join!(status, process.join());
    joined.map_err(|_| port.unavailable())?;
    let status = status.as_ref().and_then(|status| status.status.as_deref());
    if !export_exec_succeeded(status) {
        return Err(port.unavailable());
    }
    Ok(())
}

// formal: core — Check each actual read count before forwarding a chunk, then verify exact byte count and digest at EOF. | provider::home_export_transfer_policy::export_archive_advance
async fn pump<P: ExportArchivePort>(
    mut reader: impl AsyncRead + Unpin,
    send: &mpsc::Sender<Result<Vec<u8>, P::Error>>,
    expected: ExportArchiveIdentity<'_>,
    port: &P,
) -> Result<(), P::Error> {
    let mut digest = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let count = reader
            .read(&mut buffer)
            .await
            .map_err(|_| port.unavailable())?;
        if export_archive_eof(count) {
            break;
        }
        size = export_archive_advance(size, count as u64, expected.size_bytes)
            .ok_or_else(|| port.invalid())?;
        digest.update(&buffer[..count]);
        send.send(Ok(buffer[..count].to_vec()))
            .await
            .map_err(|_| port.unavailable())?;
    }
    if !export_archive_size_matches(size, expected.size_bytes)
        || !export_archive_digest_matches(&format!("{:x}", digest.finalize()), expected.sha256)
    {
        return Err(port.invalid());
    }
    Ok(())
}

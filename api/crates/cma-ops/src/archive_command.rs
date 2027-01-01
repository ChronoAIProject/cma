//! Dispatch the explicit retirement archive command using the original application custody ports.

use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

use crate::archive_command_rules::{
    archive_command_completion_plan, archive_command_enabled, archive_command_invocation,
    archive_command_path_disjoint, archive_command_path_shape, archive_command_read_custody,
    archive_command_readback_operands, archive_command_verification_binding,
    archive_command_verification_digests, ArchiveCommand, ArchiveCompletionReceipt,
    ArchiveObjectIdentity,
};
use crate::archive_readback::digest;

pub type Result<T> = std::result::Result<T, &'static str>;
pub const REFUSED: &str =
    "retirement archive command refused or incomplete; reconcile the original operation";

pub struct ArchiveCredentialInput {
    pub bucket: String,
    pub create_token_file: Option<PathBuf>,
    pub verify_token_file: PathBuf,
}

pub struct ArchiveConfiguration<Receipt> {
    pub enabled: bool,
    pub request_file: PathBuf,
    pub output_file: PathBuf,
    pub custody: Option<ArchiveCredentialInput>,
    pub restore_directory: Option<PathBuf>,
    pub manifest_reference: Option<Receipt>,
}

pub struct ArchiveCommandRequest<'a> {
    pub operation: &'a str,
    pub exclusion_receipt: &'a Path,
    pub roots: Vec<&'a Path>,
}

pub struct ArchiveVerified<Receipt> {
    pub format: u32,
    pub operation_id: String,
    pub manifest: Receipt,
    pub custody_sha256: String,
    pub restore_sha256: String,
}

pub struct ArchiveDryRun {
    pub files: usize,
    pub documents: u64,
    pub external_objects: usize,
    pub manifest_bytes: Vec<u8>,
}

/// Owns the original application types, operator codecs, guarded store and custody driver.
#[async_trait::async_trait]
pub trait ArchiveCommandBackend: Sync {
    type Request: Sync;
    type Store: Sync;
    type Custody: Sync;
    type Receipt: Sync;
    type Manifest: Sync;
    type Blobs: Sync;
    type Readback;

    fn read_private(&self, path: &Path, max_bytes: usize) -> Result<Vec<u8>>;
    fn publish_private(&self, path: &Path, bytes: &[u8]) -> Result<()>;
    fn decode_invocation(&self, bytes: &[u8]) -> Result<ArchiveConfiguration<Self::Receipt>>;
    fn decode_request(&self, bytes: &[u8]) -> Result<Self::Request>;
    fn request<'a>(&self, request: &'a Self::Request) -> ArchiveCommandRequest<'a>;
    fn require_request(&self, request: &Self::Request) -> Result<()>;
    fn read_only_custody(
        &self,
        bucket: String,
        operation: String,
        verify_token_file: PathBuf,
    ) -> Result<Self::Custody>;
    fn document_storage(&self) -> Result<Self::Blobs>;
    async fn open_store(&self) -> Result<Self::Store>;
    async fn inspect(&self, store: &Self::Store, request: &Self::Request) -> Result<Value>;
    async fn readback(
        &self,
        custody: &Self::Custody,
        manifest: &Self::Receipt,
        request: &Self::Request,
        bytes: &[u8],
        destination: &Path,
    ) -> Result<Self::Readback>;
    fn encode_readback(&self, result: &Self::Readback) -> Result<Vec<u8>>;
    async fn manifest_receipt(
        &self,
        store: &Self::Store,
        request: &Self::Request,
        bytes: &[u8],
    ) -> Result<Self::Receipt>;
    async fn read_manifest(
        &self,
        custody: &Self::Custody,
        receipt: &Self::Receipt,
        request: &Self::Request,
        bytes: &[u8],
    ) -> Result<Self::Manifest>;
    async fn verify_current(
        &self,
        store: &Self::Store,
        request: &Self::Request,
        bytes: &[u8],
        custody: &Self::Custody,
        blobs: &Self::Blobs,
        manifest: &Self::Manifest,
    ) -> Result<()>;
    fn dry_run(&self, manifest: &Self::Manifest) -> Result<ArchiveDryRun>;
    async fn restore_receipt(
        &self,
        store: &Self::Store,
        request: &Self::Request,
        bytes: &[u8],
    ) -> Result<Self::Receipt>;
    async fn read_receipt(
        &self,
        custody: &Self::Custody,
        receipt: &Self::Receipt,
    ) -> Result<Vec<u8>>;
    fn decode_verification(&self, bytes: &[u8]) -> Result<ArchiveVerified<Self::Receipt>>;
    fn receipt<'a>(&self, receipt: &'a Self::Receipt) -> ArchiveObjectIdentity<'a>;
    fn custody_sha256(&self, manifest: &Self::Manifest) -> Result<String>;
    fn valid_restore_sha256(&self, digest: &str) -> bool;
    async fn archive_pending(
        &self,
        store: &Self::Store,
        request: &Self::Request,
        bytes: &[u8],
    ) -> Result<bool>;
    async fn retain_verification(
        &self,
        store: &Self::Store,
        request: &Self::Request,
        bytes: &[u8],
        verification: &[u8],
    ) -> Result<()>;
    async fn complete(
        &self,
        store: &Self::Store,
        request: &Self::Request,
        bytes: &[u8],
        receipt: ArchiveCompletionReceipt<'_>,
    ) -> Result<()>;
}

// formal: blocked — The private filesystem, Serde and async store/custody traits execute the command selected by archive_command_invocation and archive_command_enabled. | archive_command_boundary::command_admission_preserves_routes_and_read_limits
pub async fn command<Backend: ArchiveCommandBackend>(
    backend: &Backend,
    arguments: &[String],
) -> Result<String> {
    let invocation = archive_command_invocation(arguments).ok_or(REFUSED)?;
    let configuration_path = Path::new(invocation.configuration_file);
    let configuration = backend
        .decode_invocation(&backend.read_private(configuration_path, invocation.max_file_bytes)?)?;
    if !archive_command_enabled(&invocation.command, configuration.enabled) {
        return Err(REFUSED);
    }
    let bytes = backend.read_private(&configuration.request_file, invocation.max_file_bytes)?;
    let request = backend.decode_request(&bytes)?;
    let fields = backend.request(&request);
    validate_paths(&configuration, &fields, configuration_path)?;
    if matches!(invocation.command, ArchiveCommand::Readback) {
        backend.require_request(&request)?;
        let custody = read_only_custody(backend, configuration.custody, fields.operation)?;
        let (manifest, directory) = archive_command_readback_operands(
            configuration.manifest_reference,
            configuration.restore_directory,
        )
        .ok_or(REFUSED)?;
        let result = backend
            .readback(&custody, &manifest, &request, &bytes, &directory)
            .await?;
        let output = &configuration.output_file;
        if !archive_command_path_shape(output.is_absolute(), false) {
            return Err(REFUSED);
        }
        return publish(backend, output, backend.encode_readback(&result)?);
    }

    let store = backend.open_store().await?;
    if matches!(invocation.command, ArchiveCommand::Inspect) {
        let value = backend.inspect(&store, &request).await?;
        return publish_value(backend, &configuration.output_file, &value);
    }

    backend.require_request(&request)?;
    let custody = read_only_custody(backend, configuration.custody, fields.operation)?;
    let blobs = backend.document_storage()?;
    let manifest_receipt = backend.manifest_receipt(&store, &request, &bytes).await?;
    let manifest = backend
        .read_manifest(&custody, &manifest_receipt, &request, &bytes)
        .await?;
    match invocation.command {
        ArchiveCommand::DryRun => {
            backend
                .verify_current(&store, &request, &bytes, &custody, &blobs, &manifest)
                .await?;
            let dry_run = backend.dry_run(&manifest)?;
            publish_value(
                backend,
                &configuration.output_file,
                &json!({"format":1,"dry_run":true,"apply_authority":false,"custody_verified":false,
                    "files":dry_run.files,"documents":dry_run.documents,"external_objects":dry_run.external_objects,
                    "inventory_sha256":digest(&dry_run.manifest_bytes)}),
            )
        }
        ArchiveCommand::Complete => {
            let restore_receipt = backend.restore_receipt(&store, &request, &bytes).await?;
            let restore_bytes = backend.read_receipt(&custody, &restore_receipt).await?;
            let verification = backend.decode_verification(&restore_bytes)?;
            if !archive_command_verification_binding(
                verification.format,
                &verification.operation_id,
                fields.operation,
                backend.receipt(&verification.manifest),
                backend.receipt(&manifest_receipt),
            ) {
                return Err(REFUSED);
            }
            let retained_custody = backend.custody_sha256(&manifest)?;
            if !archive_command_verification_digests(
                &verification.custody_sha256,
                &retained_custody,
                backend.valid_restore_sha256(&verification.restore_sha256),
            ) {
                return Err(REFUSED);
            }
            let pending = backend.archive_pending(&store, &request, &bytes).await?;
            let plan = archive_command_completion_plan(
                pending,
                backend.receipt(&manifest_receipt).sha256,
                &verification.custody_sha256,
                backend.receipt(&restore_receipt).sha256,
            );
            if plan.verify_current {
                backend
                    .verify_current(&store, &request, &bytes, &custody, &blobs, &manifest)
                    .await?;
            }
            backend
                .retain_verification(&store, &request, &bytes, &restore_bytes)
                .await?;
            backend
                .complete(&store, &request, &bytes, plan.receipt)
                .await?;
            publish_value(
                backend,
                &configuration.output_file,
                &json!({"format":1,"verified_archive":true,"source_deletion_performed":false,"request_sha256":digest(&bytes)}),
            )
        }
        ArchiveCommand::Inspect | ArchiveCommand::Readback => Err(REFUSED),
    }
}

// formal: core — Qualify the actual credential presence and writer-token absence before constructing the same read-only provider. | archive_command_rules::archive_command_read_custody
fn read_only_custody<Backend: ArchiveCommandBackend>(
    backend: &Backend,
    configuration: Option<ArchiveCredentialInput>,
    operation: &str,
) -> Result<Backend::Custody> {
    let has_writer_token = configuration
        .as_ref()
        .is_some_and(|input| input.create_token_file.is_some());
    let configuration =
        archive_command_read_custody(configuration, has_writer_token).ok_or(REFUSED)?;
    backend.read_only_custody(
        configuration.bucket,
        operation.to_owned(),
        configuration.verify_token_file,
    )
}

// formal: core — The std path observations supply the exact path and source-prefix checks in their original order. | archive_command_rules::archive_command_path_disjoint
fn validate_paths<Receipt>(
    configuration: &ArchiveConfiguration<Receipt>,
    request: &ArchiveCommandRequest<'_>,
    invocation_path: &Path,
) -> Result<()> {
    let mut paths = vec![
        invocation_path,
        configuration.request_file.as_path(),
        configuration.output_file.as_path(),
        request.exclusion_receipt,
    ];
    if let Some(path) = &configuration.restore_directory {
        paths.push(path);
    }
    if let Some(custody) = &configuration.custody {
        paths.push(&custody.verify_token_file);
        if let Some(path) = &custody.create_token_file {
            paths.push(path);
        }
    }
    for path in paths {
        let absolute = path.is_absolute();
        let has_parent = absolute
            && path
                .components()
                .any(|component| matches!(component, Component::ParentDir));
        if !archive_command_path_shape(absolute, has_parent) {
            return Err(REFUSED);
        }
        let under_root: Vec<_> = request
            .roots
            .iter()
            .map(|root| path.starts_with(root))
            .collect();
        if !archive_command_path_disjoint(&under_root) {
            return Err(REFUSED);
        }
    }
    Ok(())
}

// formal: blocked — Serde produces the original JSON value bytes after archive_command_path_shape checks its absolute path. | archive_command_boundary::command_paths_refuse_parent_and_source_overlap
fn publish_value(
    backend: &impl ArchiveCommandBackend,
    path: &Path,
    value: &Value,
) -> Result<String> {
    if !archive_command_path_shape(path.is_absolute(), false) {
        return Err(REFUSED);
    }
    publish(
        backend,
        path,
        serde_json::to_vec(value).map_err(|_| REFUSED)?,
    )
}

// formal: blocked — The private filesystem publisher writes the supplied bytes after caller admission by archive_command_path_shape. SHA-256 and Serde render the original receipt. | archive_command_boundary::command_paths_refuse_parent_and_source_overlap
fn publish(backend: &impl ArchiveCommandBackend, path: &Path, bytes: Vec<u8>) -> Result<String> {
    backend.publish_private(path, &bytes).map_err(|_| REFUSED)?;
    Ok(
        json!({"format":1,"evidence_sha256":digest(&bytes),"evidence_bytes":bytes.len()})
            .to_string(),
    )
}

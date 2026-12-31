//! Manifest is the only format commit point. Missing/partial V2 never means V1.
mod aborted;
mod descriptor;
#[cfg(test)]
mod diagnostics_tests;
pub(crate) mod io;
mod publication;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[allow(dead_code)]
pub(crate) mod v1_reader;
#[cfg(test)]
#[allow(dead_code)]
mod v1_validation;

use std::fs::File;
use std::sync::Arc;

use cma_runtime::ledger_descriptor::{
    descriptor_generation_at_least_birth, descriptor_path_matches, exact_intent_encoding,
    historical_generation_matches, PAGES,
};
use cma_runtime::ledger_publication::{publication_descriptor_matches, publication_entry};
use cma_runtime::ledger_selection::{
    guard_inode_set_matches, guard_opening, guard_path_metadata, guard_writer_matches, ledger_open,
    retained_device_differs, retained_version_requires_conversion, selection_probe_name,
    selection_route, unpublished_step, GuardOpening, LedgerOpen, SelectionProbe, SelectionRoute,
    UnpublishedObservation, UnpublishedStep, LOCK, MANIFEST,
};

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::Ledger;
use descriptor::{ConversionIntent, Descriptor, Predecessor, LIVE_VERSION};

pub(crate) use cma_runtime::ledger_descriptor::BARRIER;
const TEMP: &str = ".mutation-ledger-v2.current.tmp";
const STAGE: &str = ".mutation-ledger-v2.preparing";
const DATABASE: &str = "mutation-ledger-v2";

pub(crate) struct Selection {
    fresh: bool,
    pending_publication: Option<Publication>,
    descriptor: Option<Descriptor>,
    writer: Option<Arc<File>>,
}

enum Publication {
    Fresh,
    Conversion,
}

pub(crate) struct Guard {
    descriptor: Descriptor,
    config: RuntimeConfig,
    pub(crate) writer: Arc<File>,
    inodes: [(u64, u64); 3],
}

impl Guard {
    // formal: core — Bind the held writer handle to the original lock slot after observing the guarded paths. | ledger_selection::guard_writer_matches
    fn new(descriptor: Descriptor, config: RuntimeConfig, writer: Arc<File>) -> Result<Self> {
        let inodes = inodes(&config)?;
        use std::os::unix::fs::MetadataExt;
        let metadata = writer
            .metadata()
            .map_err(|error| hold_io("guard.writer_metadata", "inspect_writer_metadata", error))?;
        if !guard_writer_matches(inodes, (metadata.dev(), metadata.ino())) {
            return Err(hold_at("guard.writer_inode"));
        }
        Ok(Self {
            descriptor,
            config,
            writer,
            inodes,
        })
    }
    // formal: core — Require the three original inodes before reloading and comparing the exact descriptor. | ledger_selection::guard_inode_set_matches
    pub(crate) fn verify(&self) -> Result<()> {
        if !guard_inode_set_matches(inodes(&self.config)?, self.inodes)
            || !publication_descriptor_matches(
                &publication::descriptor_fields(&Descriptor::load(&self.config)?),
                &publication::descriptor_fields(&self.descriptor),
            )
        {
            return Err(hold_at("guard.identity"));
        }
        self.descriptor.verify(self.descriptor.base_markers())?;
        self.descriptor
            .verify(self.descriptor.markers(self.config.generation))?;
        crate::persistent_home::verify(&self.config)?;
        Ok(())
    }
    // formal: core — Pass the decoded store and observed generations to the guard, then verify or publish its chosen barrier. | ledger_selection::guard_opening
    pub(crate) fn opening(&self, store: &[u8], previous: u64) -> Result<()> {
        let rendered = uuid::Uuid::from_slice(store).map(|id| id.to_string()).ok();
        let action = guard_opening(
            rendered.as_deref().map(str::as_bytes),
            self.descriptor.store.as_bytes(),
            previous,
            self.descriptor.born,
            self.config.generation,
        );
        if matches!(action, GuardOpening::Hold) {
            return Err(hold_at("guard.store_or_generation"));
        }
        self.descriptor.verify(self.descriptor.base_markers())?;
        if matches!(action, GuardOpening::PublishSuccessor) {
            let root = self
                .config
                .state_root
                .join(format!("process-generation-{}", self.config.generation));
            // A half-published new scope holds. Never repair a missing barrier
            // in an already used scope by treating the scope as fresh.
            if io::exists(&root)? {
                return Err(hold_at("guard.existing_generation"));
            }
            self.descriptor
                .publish(self.descriptor.markers(self.config.generation))?;
        }
        self.verify()
    }
}

// formal: core — Interpret the proved probe order and perform only the selected read and writer effects. | ledger_selection::selection_route
/// Called under the construction writer lock, before home initialization.
pub(crate) fn select(config: &RuntimeConfig) -> Result<Selection> {
    let root = &config.state_root;
    let mut state = SelectionRoute::Inspect(SelectionProbe::Conversion);
    loop {
        match state {
            SelectionRoute::Inspect(probe) => {
                let path = root.join(selection_probe_name(probe));
                state = selection_route(probe, io::exists(&path)?);
            }
            SelectionRoute::ResumeConversion => {
                retained_transfer(config)?;
                let writer = Arc::new(io::lock(&root.join(LOCK), false)?);
                let intent = ConversionIntent::read(config)?;
                return Ok(Selection {
                    fresh: false,
                    pending_publication: Some(Publication::Conversion),
                    descriptor: Some(intent.target),
                    writer: Some(writer),
                });
            }
            SelectionRoute::ResumeFresh => {
                retained_transfer(config)?;
                let writer = Arc::new(io::lock(&root.join(LOCK), false)?);
                let descriptor = publication::inspect(config)?;
                return Ok(Selection {
                    fresh: false,
                    pending_publication: Some(Publication::Fresh),
                    descriptor: Some(descriptor),
                    writer: Some(writer),
                });
            }
            SelectionRoute::OpenRetained => {
                retained_transfer(config)?;
                let writer = Arc::new(io::lock(&root.join(LOCK), false)?);
                let descriptor = Descriptor::load(config)?;
                descriptor.verify(descriptor.base_markers())?;
                return Ok(Selection {
                    fresh: false,
                    pending_publication: None,
                    descriptor: Some(descriptor),
                    writer: Some(writer),
                });
            }
            SelectionRoute::RecoverAborted => {
                retained_transfer(config)?;
                let writer = Arc::new(io::lock(&root.join(LOCK), false)?);
                aborted::discard(config)?;
                return Ok(Selection {
                    fresh: true,
                    pending_publication: None,
                    descriptor: None,
                    writer: Some(writer),
                });
            }
            SelectionRoute::InspectUnpublished => break,
        }
    }
    for name in [STAGE, DATABASE, TEMP, publication::CONVERSION_STAGE] {
        if io::exists(&config.state_root.join(name))? {
            return Err(hold_at("selection.partial_v2"));
        }
    }
    for path in [
        config.checkpoint_root.join("runtime-state").join(BARRIER),
        config.state_root.join("mutation-authority").join(BARRIER),
        config.state_root.join("runtime-mutations").join(BARRIER),
    ] {
        if io::exists(&path)? {
            return Err(hold_at("selection.required_barrier"));
        }
    }
    // Legacy/no-home and previously initialized homes retain V1. An empty G+1
    // process root does not establish freshness of the retained home.
    let mut step = unpublished_step(UnpublishedObservation::HomeAssigned(
        config.home_identity.is_some(),
    ));
    if matches!(step, UnpublishedStep::InspectBinding) {
        step = unpublished_step(UnpublishedObservation::BindingPresent(io::exists(
            &root.join("home-binding"),
        )?));
    }
    if matches!(step, UnpublishedStep::InspectTransfer) {
        step = unpublished_step(UnpublishedObservation::TransferEmpty(io::empty(
            &config.checkpoint_root.join("runtime-state"),
        )?));
    }
    let mut fresh = matches!(step, UnpublishedStep::InspectState);
    if fresh {
        io::directories(&config.state_root)?;
        for entry in std::fs::read_dir(&config.state_root)
            .map_err(|error| hold_io("selection.state_inventory", "read_state_directory", error))?
        {
            let entry = entry
                .map_err(|error| hold_io("selection.state_entry", "read_state_entry", error))?;
            if !publication_entry(
                entry.file_name().as_encoded_bytes(),
                &["workspace-removal-writer-v1.lock"],
            ) || !exact_intent_encoding(&io::read(&entry.path())?, &[])
            {
                fresh = false;
                break;
            }
        }
        if fresh {
            retained_transfer(config)?;
        }
    }
    Ok(Selection {
        fresh,
        pending_publication: None,
        descriptor: None,
        writer: None,
    })
}

impl Selection {
    // formal: core — Execute only the checked retained, fresh or legacy open action. | ledger_selection::ledger_open
    /// Called after home initialization, still before installation/effects.
    pub(crate) async fn open(self, config: &RuntimeConfig) -> Result<Option<Arc<Ledger>>> {
        let (descriptor, writer) = match ledger_open(
            self.descriptor,
            self.writer,
            self.pending_publication,
            self.fresh,
        ) {
            LedgerOpen::Hold => return Err(hold_at("selection.writer_absent")),
            LedgerOpen::Legacy => return Ok(None),
            LedgerOpen::Retained(mut descriptor, writer, pending) => {
                match pending {
                    Some(Publication::Fresh) => publication::resume(config, &descriptor)?,
                    Some(Publication::Conversion) => {
                        publication::resume_conversion(config, &descriptor)?
                    }
                    None => {}
                }
                if retained_version_requires_conversion(descriptor.version) {
                    descriptor = prepare_conversion(config, descriptor).await?;
                    publication::resume_conversion(config, &descriptor)?;
                }
                (descriptor, writer)
            }
            LedgerOpen::Fresh(writer) => {
                let writer = match writer {
                    Some(writer) => writer,
                    None => Arc::new(io::lock(&config.state_root.join(LOCK), true)?),
                };
                #[cfg(test)]
                tests::checkpoint(&config.state_root, "locked")?;
                let stage = config.state_root.join(STAGE);
                let ledger = Ledger::open(stage.clone(), config.clone(), true, PAGES).await?;
                #[cfg(test)]
                tests::checkpoint(&config.state_root, "database")?;
                let store = ledger.store_id().await?;
                ledger.close().await?;
                #[cfg(test)]
                tests::checkpoint(&config.state_root, "closed")?;
                let descriptor = Descriptor::new(config, store)?;
                publication::begin(config, &descriptor)?;
                #[cfg(test)]
                tests::checkpoint(&config.state_root, "intent")?;
                publication::resume(config, &descriptor)?;
                (descriptor, writer)
            }
        };
        let guard = Arc::new(Guard::new(descriptor, config.clone(), writer)?);
        let ledger = Ledger::open_guarded(
            config.state_root.join(DATABASE),
            config.clone(),
            PAGES,
            guard,
        )
        .await?;
        Ok(Some(Arc::new(ledger)))
    }
}

// formal: core — Validate the source generation against the configured generation and the staged generation against the source. | ledger_descriptor::historical_generation_matches
async fn prepare_conversion(
    config: &RuntimeConfig,
    mut descriptor: Descriptor,
) -> Result<Descriptor> {
    let root = &config.state_root;
    for name in [STAGE, TEMP, publication::PREDECESSOR] {
        if io::exists(&root.join(name))? {
            return Err(hold_at("conversion.ambiguous_source"));
        }
    }
    crate::persistent_home::verify(config)?;
    let source = root.join(DATABASE);
    let stage = root.join(publication::CONVERSION_STAGE);
    let mut generation = 0;
    let proof = crate::ledger_storage::inspect_retained(&source, PAGES, |database| {
        generation = descriptor.database_generation(database)?;
        if !descriptor_generation_at_least_birth(config.generation, generation) {
            return Err(hold_at("conversion.source_generation"));
        }
        Ok(())
    })?;
    descriptor.verify(descriptor.markers(generation))?;
    let source_sha256 = proof.sha256_at(&source)?;
    aborted::discard_conversion_stage(&stage)?;
    crate::ledger_storage::stage_retained_copy(&source, &stage, &proof)?;
    #[cfg(test)]
    tests::checkpoint(root, "conversion-copied")?;
    Ledger::upgrade_staged_indexed_copy(
        stage.clone(),
        config.clone(),
        PAGES,
        descriptor.store.clone(),
    )
    .await?;
    #[cfg(test)]
    tests::checkpoint(root, "conversion-upgraded")?;
    proof.verify_at(&source)?;
    descriptor.version = LIVE_VERSION;
    descriptor.predecessor = Some(Predecessor {
        generation,
        database_sha256: source_sha256,
    });
    let target = crate::ledger_storage::inspect_retained(&stage, PAGES, |database| {
        if !historical_generation_matches(descriptor.database_generation(database)?, generation) {
            return Err(hold_at("conversion.target_generation"));
        }
        crate::ledger_storage::require_incremental(database)
    })?;
    let intent = ConversionIntent {
        version: 1,
        target: descriptor.clone(),
        target_sha256: target.sha256_at(&stage)?,
    };
    crate::fs_durability::sync_tree(&stage)
        .map_err(|error| hold_io("conversion.stage_sync", "sync_converted_store", error))?;
    proof.verify_at(&source)?;
    target.verify_at(&stage)?;
    publication::write_conversion_intent(config, &intent)?;
    #[cfg(test)]
    tests::checkpoint(root, "conversion-intent")?;
    Ok(descriptor)
}

// Exact recognition only: no general exception to the installation scanner.
// formal: no decision — Load the descriptor and verify the base and configured-generation markers in order.
pub(crate) fn installation_marker(config: &RuntimeConfig) -> Result<()> {
    let descriptor = Descriptor::load(config)?;
    descriptor.verify(descriptor.base_markers())?;
    descriptor.verify(descriptor.markers(config.generation))
}

// formal: core — Require the assigned home and exact transfer path before inspecting the retained roots. | ledger_descriptor::descriptor_path_matches
fn retained_transfer(config: &RuntimeConfig) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let transfer = config
        .process_env
        .get("TMPDIR")
        .ok_or_else(|| hold_at("transfer.tmpdir_missing"))?;
    if config.home_identity.is_none()
        || !descriptor_path_matches(
            &crate::paths::path_parts(&std::path::Path::new(transfer).join("cma-checkpoints")),
            &crate::paths::path_parts(&config.checkpoint_root),
        )
    {
        return Err(hold_at("transfer.assignment_roots"));
    }
    // Kata can expose each subpath of one retained claim as a distinct
    // virtio-fs device. Device equality is not proof of retained-root identity.
    let mut device = None;
    let mut different_devices = false;
    for path in [
        &config.home,
        &config.state_root,
        std::path::Path::new(transfer),
    ] {
        io::directories(path)?;
        let dev = std::fs::symlink_metadata(path)
            .map_err(|error| {
                hold_io(
                    "transfer.root_metadata",
                    "inspect_assigned_root_metadata",
                    error,
                )
            })?
            .dev();
        different_devices |= retained_device_differs(device, dev);
        device = Some(dev);
    }
    if different_devices {
        tracing::warn!(predicate = "transfer.same_device");
    }
    Ok(())
}

// formal: no decision — Construct the original hold code and message.
fn hold() -> RuntimeError {
    RuntimeError::rejected(
        "mutation_ledger_format_hold",
        "runtime mutation ledger format requires verification",
    )
}

// Predicate names are fixed source literals, logged separately because legacy
// adapters recognize the exact wire code/detail pair. Never log paths,
// identities, metadata contents, or the operating system error's payload.
// formal: no decision — Log the named predicate and return the original hold response.
fn hold_at(predicate: &'static str) -> RuntimeError {
    tracing::error!(
        predicate,
        "runtime mutation ledger format requires verification"
    );
    hold()
}

// Preserve the actual failing syscall category without formatting its payload.
// formal: no decision — Log the observed syscall category and return the original hold response.
fn hold_io(
    predicate: &'static str,
    operation: &'static str,
    error: std::io::Error,
) -> RuntimeError {
    tracing::error!(predicate, operation, object_role = "ledger_format", error_kind = ?error.kind(), raw_errno = error.raw_os_error(),
        "runtime mutation ledger format requires verification");
    hold()
}

// formal: core — Check the observed file kind and link count at each original slot, then return the observed inode pair. | ledger_selection::guard_path_metadata
fn inodes(config: &RuntimeConfig) -> Result<[(u64, u64); 3]> {
    use std::os::unix::fs::MetadataExt;
    let paths = [
        config.state_root.join(DATABASE),
        config.state_root.join(DATABASE).join("ledger.sqlite3"),
        config.state_root.join(LOCK),
    ];
    let mut result = [(0, 0); 3];
    for (index, path) in paths.iter().enumerate() {
        io::directories(path.parent().ok_or_else(hold)?)?;
        let metadata = std::fs::symlink_metadata(path).map_err(|error| {
            hold_io(
                "guard.path_metadata",
                "inspect_guarded_path_metadata",
                error,
            )
        })?;
        if !guard_path_metadata(
            index,
            metadata.is_dir(),
            metadata.is_file(),
            metadata.nlink(),
        ) {
            return Err(hold_at("guard.path_type_or_links"));
        }
        result[index] = (metadata.dev(), metadata.ino());
    }
    Ok(result)
}

/// Decode captured metadata without selecting, locking or opening a store.
// formal: no decision — Decode and return the original birth generation and canonical encoding.
pub(crate) fn inspect_descriptor(config: &RuntimeConfig, bytes: &[u8]) -> Result<(u64, Vec<u8>)> {
    let descriptor = Descriptor::decode(config, bytes)?;
    Ok((descriptor.born, descriptor.bytes()?))
}

/// Archives can pin the exact descriptor that was active before conversion.
// formal: no decision — Encode the historical descriptor for the observed predecessor, if present.
pub(crate) fn converted_predecessor_descriptor(
    config: &RuntimeConfig,
    bytes: &[u8],
) -> Result<Option<Vec<u8>>> {
    let descriptor = Descriptor::decode(config, bytes)?;
    descriptor
        .predecessor
        .as_ref()
        .map(|_| descriptor.historical().bytes())
        .transpose()
}

//! A durable intent authorizes only completing its exact, unused fresh store.
//! No-intent initial staging recovery is separately bounded in aborted.
use std::path::{Path, PathBuf};

use cma_runtime::filesystem_rules::descriptor_identity_matches;
use cma_runtime::ledger_descriptor::{
    descriptor_path_matches, exact_intent_encoding, historical_fresh_intent,
    historical_generation_matches,
};
use cma_runtime::ledger_publication::{
    conversion_intent_paths, conversion_manifest, conversion_recovery, observed_publication_entry,
    publication_barrier, publication_consumption, publication_descriptor_matches,
    publication_digest, publication_entry, publication_layout, ConversionDatabases,
    ConversionManifestStep, ConversionRecovery, PublicationBarrier, PublicationDescriptor,
    PublicationEntry, PublicationStep,
};

use super::{
    descriptor::{ConversionIntent, Descriptor},
    hold_at, hold_io, io, BARRIER, DATABASE, LOCK, MANIFEST, STAGE, TEMP,
};
use crate::config::RuntimeConfig;
use crate::failure::Result;
use crate::mutation_ledger::Ledger;

pub(super) const INTENT: &str = ".mutation-ledger-v2.fresh.json";
pub(super) const CONVERSION_INTENT: &str = ".mutation-ledger-ring.conversion.json";
pub(super) const CONVERSION_STAGE: &str = ".mutation-ledger-ring.preparing";
const CONVERSION_TEMP: &str = ".mutation-ledger-ring.current.tmp";
const CONVERSION_INTENT_TEMP: &str = ".mutation-ledger-ring.conversion.tmp";
pub(super) const PREDECESSOR: &str = ".mutation-ledger-ring.predecessor";

pub(super) use super::descriptor::FreshIntent;

// formal: no decision — Inspect the selected fresh store, seal its digest, sync it and create the intent in order.
pub(super) fn begin(config: &RuntimeConfig, descriptor: &Descriptor) -> Result<()> {
    let stage = config.state_root.join(STAGE);
    let proof = fresh_database(config, descriptor, &stage)?;
    let intent = FreshIntent::sealed(descriptor.clone(), proof.sha256_at(&stage)?);
    crate::fs_durability::sync_tree(&stage)
        .map_err(|error| hold_io("publication.stage_sync", "sync_stage_tree", error))?;
    proof.verify_at(&stage)?;
    crate::publication_qualification::stop_before_intent()?;
    io::create(&config.state_root.join(INTENT), &intent.bytes()?)
}

// formal: no decision — Read and verify the retained intent, then return its original target descriptor.
pub(super) fn inspect(config: &RuntimeConfig) -> Result<Descriptor> {
    let intent = FreshIntent::read(config)?;
    let _proof = verify(config, &intent)?;
    Ok(intent.target)
}

// formal: core — Check the retained identity, inventory and barrier observations before inspecting the selected database. | ledger_publication::publication_layout
fn verify(
    config: &RuntimeConfig,
    intent: &FreshIntent,
) -> Result<(PathBuf, crate::ledger_storage::ClosedInspection)> {
    let descriptor = &intent.target;
    crate::retirement_format::require_absent(config)?;
    crate::persistent_home::verify(config)?;
    if !historical_generation_matches(descriptor.born, config.generation)
        || !exact_intent_encoding(
            &io::read(&config.state_root.join(INTENT))?,
            &intent.bytes()?,
        )
    {
        return Err(hold_at("publication.intent_identity"));
    }
    let generation = format!("process-generation-{}", descriptor.born);
    only_entries(
        &config.state_root,
        &[
            "home-binding",
            "workspace-removal-writer-v1.lock",
            "workspace-removal-writer-v1.json",
            LOCK,
            INTENT,
            STAGE,
            DATABASE,
            TEMP,
            MANIFEST,
            "mutation-authority",
            "runtime-mutations",
            &generation,
        ],
    )?;
    only_entries(&config.state_root.join("home-binding"), &["binding.json"])?;
    if io::exists(&config.state_root.join(&generation))? {
        only_entries(
            &config.state_root.join(&generation),
            &["mutation-authority", "runtime-mutations"],
        )?;
    }
    let staged = io::exists(&config.state_root.join(STAGE))?;
    let committed = io::exists(&config.state_root.join(MANIFEST))?;
    let final_database = config.state_root.join(DATABASE);
    let published = io::exists(&final_database)?;
    let database = match publication_layout(
        staged,
        committed,
        published,
        config.state_root.join(STAGE),
        final_database,
    ) {
        PublicationStep::Hold => return Err(hold_at("publication.intent_layout")),
        PublicationStep::InspectTemporary(database) => {
            if io::exists(&config.state_root.join(TEMP))? {
                return Err(hold_at("publication.intent_layout"));
            }
            database
        }
        PublicationStep::InspectDatabase(database) => database,
    };
    for name in [TEMP, MANIFEST] {
        let path = config.state_root.join(name);
        if let PublicationEntry::Existing(path) =
            observed_publication_entry(io::exists(&path)?, path)
        {
            if !exact_intent_encoding(&io::read(&path)?, &descriptor.bytes()?) {
                return Err(hold_at("publication.intent_descriptor"));
            }
        }
    }
    // Validate every existing barrier before creating any missing barrier.
    for path in descriptor.base_markers() {
        let parent = path
            .parent()
            .ok_or_else(|| hold_at("publication.intent_layout"))?;
        if io::exists(parent)? {
            only_entries(parent, &[BARRIER])?;
        }
        match publication_barrier(io::exists(&path)?, committed) {
            PublicationBarrier::VerifyExisting => descriptor.verify([path])?,
            PublicationBarrier::HoldMissing => return Err(hold_at("publication.intent_barrier")),
            PublicationBarrier::AwaitPublication => {}
        }
    }
    let writer = fresh_database(config, descriptor, &database)?;
    let retained_digest = intent.database_sha256();
    let observed_digest = retained_digest
        .map(|_| writer.sha256_at(&database))
        .transpose()?;
    if !publication_digest(
        retained_digest.map(str::as_bytes),
        observed_digest.as_deref().map(str::as_bytes),
    ) {
        return Err(hold_at("publication.intent_database_digest"));
    }
    Ok((database, writer))
}

// formal: core — Select the historical or current fresh-store verifier from the original descriptor version. | ledger_descriptor::historical_fresh_intent
fn fresh_database(
    config: &RuntimeConfig,
    descriptor: &Descriptor,
    directory: &Path,
) -> Result<crate::ledger_storage::ClosedInspection> {
    crate::ledger_storage::inspect_closed(directory, |db| {
        if historical_fresh_intent(descriptor.version) {
            descriptor.verify_historical_fresh(db)
        } else {
            Ledger::verify_fresh_publication(db, config, &descriptor.store)?;
            crate::ledger_storage::require_incremental(db)
        }
    })
    .map_err(|_| hold_at("publication.intent_database"))
}

// formal: core — Compare each observed native directory name against the exact permitted names. | ledger_publication::publication_entry
fn only_entries(path: &Path, allowed: &[&str]) -> Result<()> {
    io::directories(path)?;
    for entry in std::fs::read_dir(path).map_err(|error| {
        hold_io(
            "publication.intent_inventory",
            "read_publication_directory",
            error,
        )
    })? {
        let entry = entry.map_err(|error| {
            hold_io(
                "publication.intent_inventory",
                "read_publication_directory",
                error,
            )
        })?;
        if !publication_entry(entry.file_name().as_encoded_bytes(), allowed) {
            return Err(hold_at("publication.intent_inventory"));
        }
    }
    Ok(())
}

// formal: no decision — Observe descriptor fields and normalized native path components in their original types.
pub(super) fn descriptor_fields(descriptor: &Descriptor) -> PublicationDescriptor<'_> {
    PublicationDescriptor {
        version: descriptor.version,
        store: descriptor.store.as_bytes(),
        sandbox: descriptor.sandbox.as_bytes(),
        home: descriptor.home.as_bytes(),
        state_root: crate::paths::path_parts(&descriptor.state_root),
        home_root: crate::paths::path_parts(&descriptor.home_root),
        transfer_root: crate::paths::path_parts(&descriptor.transfer_root),
        born: descriptor.born,
        admission: descriptor.admission.as_bytes(),
        pages: descriptor.pages,
        predecessor: descriptor
            .predecessor
            .as_ref()
            .map(|source| (source.generation, source.database_sha256.as_bytes())),
    }
}

// formal: core — Bind the selected descriptor, then recover its barriers, database, manifest and intent in that order. | ledger_publication::publication_descriptor_matches
pub(super) fn resume(config: &RuntimeConfig, descriptor: &Descriptor) -> Result<()> {
    let intent = FreshIntent::read(config)?;
    if !publication_descriptor_matches(
        &descriptor_fields(&intent.target),
        &descriptor_fields(descriptor),
    ) {
        return Err(hold_at("publication.intent_identity"));
    }
    super::retained_transfer(config)?;
    let (database, database_proof) = verify(config, &intent)?;
    let intent_identity = intent_identity(config)?;
    #[cfg(test)]
    super::tests::replace_publication_path(config, "verified");
    check_paths(config, &intent, &database_proof, &database, intent_identity)?;
    crate::fs_durability::sync_tree(&database)
        .map_err(|error| hold_io("publication.stage_sync", "sync_stage_tree", error))?;
    for (index, path) in descriptor.base_markers().into_iter().enumerate() {
        let _ = index;
        if let PublicationEntry::Missing(path) =
            observed_publication_entry(io::exists(&path)?, path)
        {
            check_paths(config, &intent, &database_proof, &database, intent_identity)?;
            descriptor.publish_marker(&path)?;
            #[cfg(test)]
            super::tests::checkpoint(&config.state_root, &format!("barrier-{index}"))?;
        }
    }
    descriptor.verify(descriptor.base_markers())?;
    #[cfg(test)]
    super::tests::checkpoint(&config.state_root, "barriers")?;
    let final_database = config.state_root.join(DATABASE);
    if !descriptor_path_matches(
        &crate::paths::path_parts(&database),
        &crate::paths::path_parts(&final_database),
    ) {
        check_paths(config, &intent, &database_proof, &database, intent_identity)?;
        crate::fs_durability::rename(&database, &final_database).map_err(|error| {
            hold_io(
                "publication.database_rename",
                "rename_database_and_sync_parents",
                error,
            )
        })?;
    }
    #[cfg(test)]
    super::tests::checkpoint(&config.state_root, "renamed")?;
    #[cfg(test)]
    super::tests::checkpoint(&config.state_root, "recovery-renamed")?;
    #[cfg(test)]
    super::tests::replace_publication_path(config, "renamed");
    check_paths(
        config,
        &intent,
        &database_proof,
        &final_database,
        intent_identity,
    )?;
    let manifest = config.state_root.join(MANIFEST);
    if let PublicationEntry::Missing(manifest) =
        observed_publication_entry(io::exists(&manifest)?, manifest)
    {
        let temporary = config.state_root.join(TEMP);
        if let PublicationEntry::Missing(path) =
            observed_publication_entry(io::exists(&temporary)?, &temporary)
        {
            io::create(path, &descriptor.bytes()?)?;
        }
        #[cfg(test)]
        super::tests::checkpoint(&config.state_root, "temporary")?;
        check_paths(
            config,
            &intent,
            &database_proof,
            &final_database,
            intent_identity,
        )?;
        crate::fs_durability::rename(&temporary, &manifest).map_err(|error| {
            hold_io(
                "publication.manifest_rename",
                "rename_manifest_and_sync_parents",
                error,
            )
        })?;
    }
    #[cfg(test)]
    super::tests::checkpoint(&config.state_root, "committed")?;
    #[cfg(test)]
    super::tests::checkpoint(&config.state_root, "recovery-committed")?;
    #[cfg(test)]
    super::tests::replace_publication_path(config, "committed");
    check_paths(
        config,
        &intent,
        &database_proof,
        &final_database,
        intent_identity,
    )?;
    consume(config, &intent)
}

// formal: no decision — Read symlink metadata and project the device and inode.
fn intent_identity(config: &RuntimeConfig) -> Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::symlink_metadata(config.state_root.join(INTENT)).map_err(|error| {
        hold_io(
            "publication.intent_identity",
            "inspect_intent_metadata",
            error,
        )
    })?;
    Ok((metadata.dev(), metadata.ino()))
}

// formal: core — Check original database and intent identities and revalidate the observed manifests and markers before publication. | filesystem_rules::descriptor_identity_matches
fn check_paths(
    config: &RuntimeConfig,
    publication: &FreshIntent,
    proof: &crate::ledger_storage::ClosedInspection,
    database: &Path,
    intent: (u64, u64),
) -> Result<()> {
    let descriptor = &publication.target;
    super::retained_transfer(config)?;
    proof
        .verify_at(database)
        .map_err(|_| hold_at("publication.intent_path_replaced"))?;
    crate::retirement_format::require_absent(config)?;
    crate::persistent_home::verify(config)?;
    let (device, inode) = intent_identity(config)?;
    if !descriptor_identity_matches(intent.0, intent.1, device, inode)
        || !exact_intent_encoding(
            &io::read(&config.state_root.join(INTENT))?,
            &publication.bytes()?,
        )
    {
        return Err(hold_at("publication.intent_identity"));
    }
    for name in [TEMP, MANIFEST] {
        let path = config.state_root.join(name);
        if let PublicationEntry::Existing(path) =
            observed_publication_entry(io::exists(&path)?, path)
        {
            if !exact_intent_encoding(&io::read(&path)?, &descriptor.bytes()?) {
                return Err(hold_at("publication.intent_descriptor"));
            }
        }
    }
    for path in descriptor.base_markers() {
        if let PublicationEntry::Existing(path) =
            observed_publication_entry(io::exists(&path)?, path)
        {
            descriptor.verify([path])?;
        }
    }
    Ok(())
}

// formal: core — Observe the retained intent, then remove the exact admitted path through the filesystem. | ledger_publication::publication_consumption
pub(super) fn consume(config: &RuntimeConfig, intent: &FreshIntent) -> Result<()> {
    let intent_path = config.state_root.join(INTENT);
    let observed = io::read(&intent_path)?;
    let path = publication_consumption(intent_path, &observed, &intent.bytes()?)
        .ok_or_else(|| hold_at("publication.intent_identity"))?;
    #[cfg(test)]
    super::tests::checkpoint(&config.state_root, "intent-removal")?;
    crate::fs_durability::remove_file(&path).map_err(|error| {
        hold_io(
            "publication.intent_consume",
            "remove_intent_and_sync_parent",
            error,
        )
    })?;
    #[cfg(test)]
    super::tests::checkpoint(&config.state_root, "intent-consumed")?;
    Ok(())
}

// formal: core — Refuse an occupied destination before reading or replacing the private temporary intent. | ledger_publication::conversion_intent_paths
pub(super) fn write_conversion_intent(
    config: &RuntimeConfig,
    intent: &ConversionIntent,
) -> Result<()> {
    let temporary = config.state_root.join(CONVERSION_INTENT_TEMP);
    let published = config.state_root.join(CONVERSION_INTENT);
    let (temporary, published) =
        conversion_intent_paths(io::exists(&published)?, temporary, published)
            .ok_or_else(|| hold_at("conversion.intent_exists"))?;
    if let PublicationEntry::Existing(partial) =
        observed_publication_entry(io::exists(&temporary)?, &temporary)
    {
        // A prefix of this private file never authorizes either rename. The
        // verified predecessor and freshly rebuilt stage authorize replacement.
        io::read(partial)?;
        crate::fs_durability::remove_file(partial)
            .map_err(|error| hold_io("conversion.intent_temp", "remove_partial_intent", error))?;
    }
    io::create(&temporary, &intent.bytes()?)?;
    conversion_rename(&temporary, &published)
}

// formal: core — Authorize the retained conversion layout, then recheck both stores before each selected rename and before consuming the intent. | ledger_publication::conversion_recovery
pub(super) fn resume_conversion(config: &RuntimeConfig, target: &Descriptor) -> Result<()> {
    let intent = ConversionIntent::read(config)?;
    if !publication_descriptor_matches(
        &descriptor_fields(&intent.target),
        &descriptor_fields(target),
    ) {
        return Err(hold_at("conversion.intent_identity"));
    }
    super::retained_transfer(config)?;
    crate::persistent_home::verify(config)?;
    let source = target.historical();
    let predecessor = target
        .predecessor
        .as_ref()
        .ok_or_else(|| hold_at("conversion.predecessor"))?;
    target.verify(target.base_markers())?;
    target.verify(target.markers(predecessor.generation))?;
    let root = &config.state_root;
    for name in [INTENT, STAGE, TEMP, CONVERSION_INTENT_TEMP] {
        if io::exists(&root.join(name))? {
            return Err(hold_at("conversion.unexpected_fresh_state"));
        }
    }
    let final_database = root.join(DATABASE);
    let old_database = root.join(PREDECESSOR);
    let staged_database = root.join(CONVERSION_STAGE);
    let retired = io::exists(&old_database)?;
    let staged = io::exists(&staged_database)?;
    let final_present = io::exists(&final_database)?;
    let manifest = root.join(MANIFEST);
    let temporary = root.join(CONVERSION_TEMP);
    let manifest_bytes = io::read(&manifest)?;
    let target_bytes = target.bytes()?;
    let (paths, publish_manifest) = match conversion_recovery(
        retired,
        staged,
        final_present,
        &old_database,
        &staged_database,
        &final_database,
        &manifest_bytes,
        &target_bytes,
    ) {
        ConversionRecovery::Hold => return Err(hold_at("conversion.layout")),
        ConversionRecovery::InspectTemporary { source, target } => {
            if io::exists(&temporary)? {
                return Err(hold_at("conversion.layout"));
            }
            (
                ConversionDatabases {
                    source,
                    target,
                    retire_source_to: None,
                    publish_target_to: None,
                },
                false,
            )
        }
        ConversionRecovery::VerifyPredecessor(paths) => {
            if !exact_intent_encoding(&manifest_bytes, &source.bytes()?) {
                return Err(hold_at("conversion.layout"));
            }
            (paths, true)
        }
    };
    let mut source_path = paths.source;
    let mut target_path = paths.target;
    let inspect = |path: &Path, expected: &Descriptor| {
        crate::ledger_storage::inspect_retained(path, expected.pages, |database| {
            if !historical_generation_matches(
                expected.database_generation(database)?,
                predecessor.generation,
            ) {
                return Err(hold_at("conversion.database_generation"));
            }
            if expected.predecessor.is_some() {
                crate::ledger_storage::require_incremental(database)?;
            }
            Ok(())
        })
    };
    let source_proof = inspect(source_path, &source)?;
    let target_proof = inspect(target_path, target)?;
    if !exact_intent_encoding(
        source_proof.sha256_at(source_path)?.as_bytes(),
        predecessor.database_sha256.as_bytes(),
    ) || !exact_intent_encoding(
        target_proof.sha256_at(target_path)?.as_bytes(),
        intent.target_sha256.as_bytes(),
    ) {
        return Err(hold_at("conversion.database_digest"));
    }
    crate::fs_durability::sync_tree(target_path)
        .map_err(|error| hold_io("conversion.target_sync", "sync_converted_store", error))?;
    let verify_paths = |source_path: &Path, target_path: &Path| -> Result<()> {
        source_proof.verify_at(source_path)?;
        target_proof.verify_at(target_path)?;
        let current = ConversionIntent::read(config)?;
        if !exact_intent_encoding(&current.bytes()?, &intent.bytes()?) {
            return Err(hold_at("conversion.intent_identity"));
        }
        Ok(())
    };
    if let Some(destination) = paths.retire_source_to {
        verify_paths(source_path, target_path)?;
        conversion_rename(source_path, destination)?;
        source_path = destination;
        #[cfg(test)]
        super::tests::checkpoint(root, "conversion-predecessor")?;
    }
    if let Some(destination) = paths.publish_target_to {
        verify_paths(source_path, target_path)?;
        conversion_rename(target_path, destination)?;
        target_path = destination;
        #[cfg(test)]
        super::tests::checkpoint(root, "conversion-target")?;
    }
    if publish_manifest {
        verify_paths(source_path, target_path)?;
        if let PublicationEntry::Existing(path) =
            observed_publication_entry(io::exists(&temporary)?, &temporary)
        {
            let previous = io::read(path)?;
            match conversion_manifest(&previous, &target_bytes) {
                ConversionManifestStep::Keep => {}
                ConversionManifestStep::RestorePrefix => {
                    // The sealed source and target authorize this exact prefix repair.
                    crate::fs_durability::remove_file(path).map_err(|error| {
                        hold_io("conversion.manifest_temp", "remove_partial_manifest", error)
                    })?;
                }
                ConversionManifestStep::Hold => {
                    return Err(hold_at("conversion.manifest_identity"))
                }
            }
        }
        if let PublicationEntry::Missing(path) =
            observed_publication_entry(io::exists(&temporary)?, &temporary)
        {
            io::create(path, &target_bytes)?;
        }
        if !exact_intent_encoding(&io::read(&temporary)?, &target_bytes)
            || !exact_intent_encoding(&io::read(&manifest)?, &manifest_bytes)
        {
            return Err(hold_at("conversion.manifest_identity"));
        }
        verify_paths(source_path, target_path)?;
        #[cfg(test)]
        super::tests::checkpoint(root, "conversion-temporary")?;
        conversion_rename(&temporary, &manifest)?;
        #[cfg(test)]
        super::tests::checkpoint(root, "conversion-committed")?;
    }
    verify_paths(source_path, target_path)?;
    let published_manifest = io::read(&manifest)?;
    let intent_path = publication_consumption(
        root.join(CONVERSION_INTENT),
        &published_manifest,
        &target_bytes,
    )
    .ok_or_else(|| hold_at("conversion.manifest_identity"))?;
    crate::fs_durability::remove_file(&intent_path).map_err(|error| {
        hold_io(
            "conversion.intent_consume",
            "remove_intent_and_sync_parent",
            error,
        )
    })?;
    #[cfg(test)]
    super::tests::checkpoint(root, "conversion-consumed")?;
    Ok(())
}

// formal: no decision — Run the filesystem rename and parent sync with the original conversion error mapping.
fn conversion_rename(source: &Path, target: &Path) -> Result<()> {
    crate::fs_durability::rename(source, target)
        .map_err(|error| hold_io("conversion.rename", "rename_and_sync_parents", error))
}

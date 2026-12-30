use std::collections::{HashMap, HashSet};

use super::{activation_id, DocumentError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("baseline_review_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_MANIFEST_BYTES: usize = 32 * 1024 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_BASELINE_OBJECTS: usize = 100_000;

/// Rule — Bound the manifest before attempting to decode it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures manifest_length_result(bytes, result)))]
pub fn manifest_length(bytes: usize) -> Result<(), DocumentError> {
    if bytes > MAX_MANIFEST_BYTES {
        Err(DocumentError::Capacity)
    } else {
        Ok(())
    }
}

/// Rule — Admit only a version-one complete inventory of a drained writer set.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures manifest_admission_result(version, complete, drained, activation@, objects, result)))]
pub fn manifest_admission(
    version: u32,
    complete: bool,
    drained: bool,
    activation: &[u8],
    objects: usize,
) -> Result<(), DocumentError> {
    if version != 1
        || !complete
        || !drained
        || !activation_id(activation)
        || objects > MAX_BASELINE_OBJECTS
    {
        return Err(DocumentError::Invalid);
    }
    Ok(())
}

/// Rule — The scan must refuse before processing a row beyond the baseline limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_scan_result(count, result)))]
pub fn baseline_scan(count: usize) -> Result<(), DocumentError> {
    if count > MAX_BASELINE_OBJECTS {
        Err(DocumentError::Capacity)
    } else {
        Ok(())
    }
}

/// Rule — Reject a second object with the same physical identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_duplicate_result(repeated, result)))]
pub fn baseline_duplicate(repeated: bool) -> Result<(), DocumentError> {
    if repeated {
        Err(DocumentError::Invalid)
    } else {
        Ok(())
    }
}

/// Rule — Bind the indexed owner and ID to the encoded record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_reference_identity_result(owner, id, encoded_owner, encoded_id, result)))]
pub fn baseline_reference_identity(
    owner: &str,
    id: &str,
    encoded_owner: Option<&str>,
    encoded_id: Option<&str>,
) -> Result<(), DocumentError> {
    if encoded_owner == Some(owner) && encoded_id == Some(id) {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — Only a decoded live row needs reference validation. A decode error stops the scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_reference_required_result(tombstone, result)))]
pub fn baseline_reference_required(
    tombstone: Result<bool, DocumentError>,
) -> Result<bool, DocumentError> {
    Ok(!tombstone?)
}

/// Rule — An installed inventory may be unbound or exactly match the requested digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_binding_result(bound, requested, result)))]
pub fn inventory_binding(
    bound: Result<Option<&str>, DocumentError>,
    requested: &str,
) -> Result<(), DocumentError> {
    match bound? {
        Some(installed) if installed != requested => Err(DocumentError::Conflict),
        _ => Ok(()),
    }
}

/// Rule — The persisted first uninstalled row cannot fall past the planned row count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_resume_result(next_row, rows, result)))]
pub fn baseline_resume(next_row: Option<usize>, rows: usize) -> Result<usize, DocumentError> {
    let start = next_row.unwrap_or(0);
    if start > rows {
        Err(DocumentError::Corrupt)
    } else {
        Ok(start)
    }
}

/// Rule — Checkpoint after every 32 installed rows and after the final installed row.
#[expect(
    clippy::manual_is_multiple_of,
    reason = "Verus models integer remainder directly"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_checkpoint_result(installed, total, result)))]
pub fn baseline_checkpoint(installed: usize, total: usize) -> bool {
    installed % 32 == 0 || installed == total
}

/// Rule — Require exactly the planned baseline rows and their single activation row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_row_count_result(observed, expected, result)))]
pub fn baseline_row_count(observed: u64, expected: u64) -> Result<(), DocumentError> {
    if observed.checked_sub(1) == Some(expected) {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — Bind, checkpoint and promotion each require one matched activation row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_activation_write_result(matched, result)))]
pub fn baseline_activation_write(matched: u64) -> Result<(), DocumentError> {
    if matched == 1 {
        Ok(())
    } else {
        Err(DocumentError::Conflict)
    }
}

/// Rule — Each distinct object adds its bytes and one object slot. Only the first object for a document adds a document slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_owner_delta_result(used@, bytes, new_document, result)))]
pub fn baseline_owner_delta(
    used: [u64; 3],
    bytes: u64,
    new_document: bool,
) -> Result<[u64; 3], DocumentError> {
    let bytes = used[1].checked_add(bytes).ok_or(DocumentError::Capacity)?;
    let objects = used[2].checked_add(1).ok_or(DocumentError::Capacity)?;
    let documents = used[0]
        .checked_add(if new_document { 1 } else { 0 })
        .ok_or(DocumentError::Capacity)?;
    Ok([documents, bytes, objects])
}

/// Rule — A live baseline projection uses schema 1 and between one and 256 retained revisions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_history_result(schema, count, result)))]
pub fn baseline_history(schema: Option<i64>, count: usize) -> Result<(), DocumentError> {
    if schema != Some(1) || count == 0 || count > super::MAX_REVISIONS {
        Err(DocumentError::Corrupt)
    } else {
        Ok(())
    }
}

/// Rule — Require the original canonical object key and exactly equal reservation in the inventory.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_source_result(requested, key, expected_key, observed, result)))]
pub fn baseline_source(
    requested: &super::DocumentSourceReservation,
    key: Option<&str>,
    expected_key: &str,
    observed: Option<&super::DocumentSourceReservation>,
) -> Result<(), DocumentError> {
    if super::option_text_equal(key, Some(expected_key)) {
        if let Some(found) = observed {
            if super::source_identity(found, requested) {
                return Ok(());
            }
        }
    }
    Err(DocumentError::Corrupt)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InventoryInstall {
    Ready,
    ValidateOnly,
    Install,
}

/// Rule — A ready inventory never reapplies counts. Both other paths validate references first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_install_result(ready, apply, result)))]
pub fn inventory_install(ready: bool, apply: bool) -> InventoryInstall {
    if ready {
        InventoryInstall::Ready
    } else if apply {
        InventoryInstall::Install
    } else {
        InventoryInstall::ValidateOnly
    }
}

/// Rule — Install a new activation only into an empty ledger.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_empty_ledger_result(existing, result)))]
pub fn baseline_empty_ledger(existing: bool) -> Result<(), DocumentError> {
    if existing {
        Err(DocumentError::Corrupt)
    } else {
        Ok(())
    }
}

/// Rule — Only a preparing or ready activation may continue.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_activation_phase_result(phase, result)))]
pub fn baseline_activation_phase(phase: Option<&str>) -> bool {
    super::option_text_equal(phase, Some("preparing"))
        || super::option_text_equal(phase, Some("ready"))
}

/// Rule — Preparing or ready state may resume only the requested activation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_activation_identity_result(activation, phase, requested, result)))]
pub fn baseline_activation_identity(
    activation: Option<&str>,
    phase: Option<&str>,
    requested: &str,
) -> Result<(), DocumentError> {
    if super::option_text_equal(activation, Some(requested)) && baseline_activation_phase(phase) {
        Ok(())
    } else {
        Err(DocumentError::Conflict)
    }
}

/// Rule — Any absent or different row stops the installation before checkpointing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_row_readback_result(exact, result)))]
pub fn baseline_row_readback(exact: bool) -> Result<(), DocumentError> {
    if exact {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BaselineCliStatus<'a> {
    Unprepared {
        dry_run: bool,
    },
    Prepared {
        phase: &'a str,
        dry_run: bool,
        installed_rows: i64,
        baseline_rows: i64,
    },
}

/// Rule — Report the exact supported phase and progress, defaulting missing counters to zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_cli_status_result(state, dry_run, result)))]
pub fn baseline_cli_status(
    state: Option<(Option<&str>, Option<i64>, Option<i64>)>,
    dry_run: bool,
) -> Result<BaselineCliStatus<'_>, &'static str> {
    let Some((phase, installed_rows, baseline_rows)) = state else {
        return Ok(BaselineCliStatus::Unprepared { dry_run });
    };
    let phase = phase.ok_or("unsupported quota phase")?;
    if !baseline_activation_phase(Some(phase)) {
        return Err("unsupported quota phase");
    }
    Ok(BaselineCliStatus::Prepared {
        phase,
        dry_run,
        installed_rows: installed_rows.unwrap_or(0),
        baseline_rows: baseline_rows.unwrap_or(0),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BaselineAccounting {
    pub documents: HashSet<(String, String)>,
    pub owners: HashMap<String, [u64; 3]>,
}

/// Rule — Fold the manifest in order. Object identity includes the digest. Document
/// identity is the owner and document pair, and each accepted object adds its full bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_accounting_result(sources@, result)))]
pub fn baseline_accounting(
    sources: &[super::DocumentSourceReservation],
) -> Result<BaselineAccounting, DocumentError> {
    let mut objects = HashSet::<(String, String, String)>::new();
    let mut documents = HashSet::<(String, String)>::new();
    let mut owners = HashMap::<String, [u64; 3]>::new();
    let mut index = 0usize;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use vstd::laws_eq::obeys_deep_eq;
        broadcast use vstd::laws_eq::group_laws_eq;
        reveal(obeys_deep_eq);
        assert(obeys_deep_eq::<String>());
        assert(obeys_deep_eq::<(String, String)>());
        assert(obeys_deep_eq::<(String, String, String)>());
        reveal(vstd::std_specs::hash::hash_map_deep_view_impl);
        assert(owners.deep_view() =~= Map::<Seq<char>, Seq<u64>>::empty());
        assert(objects.deep_view() =~= Set::empty());
        assert(documents.deep_view() =~= Set::empty());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= sources.len(),
        vstd::laws_eq::obeys_deep_eq::<String>(),
        vstd::laws_eq::obeys_deep_eq::<(String, String)>(),
        vstd::laws_eq::obeys_deep_eq::<(String, String, String)>(),
        baseline_accounting_invariant(sources@, index as int, &objects, &documents, &owners),
        decreases sources.len() - index
    ))]
    while index < sources.len() {
        let source = &sources[index];
        let validated = super::checked_source(source);
        if let Err(error) = validated {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let at = index as int;
                let before = baseline_prefix(sources@, at)->Ok_0;
                assert(baseline_extend(before, sources@[at]) == Err(error));
                assert(baseline_refusal_at(sources@, at, error));
            }
            return Err(error);
        }
        let owner = source.owner_hash.clone();
        let document = source.document_id.as_str();
        let digest = source.sha256.as_str();
        let object_key = (owner.clone(), document.to_owned(), digest.to_owned());
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost previous_objects = objects;
            let ghost previous_documents = documents;
            let ghost previous_owners = owners;
        }
        let new_object = objects.insert(object_key);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            vstd::std_specs::hash::lemma_hash_set_insert_ensures_if_obeys_deep_eq(
                &previous_objects, &objects, object_key, new_object,
            );
            assert(object_key.deep_view() == (source.owner_hash@, source.document_id@, source.sha256@));
        }
        if !new_object {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let at = index as int;
                let before = baseline_prefix(sources@, at)->Ok_0;
                assert(baseline_extend(before, sources@[at]) == Err(DocumentError::Invalid));
                assert(baseline_refusal_at(sources@, at, DocumentError::Invalid));
            }
            return Err(DocumentError::Invalid);
        }
        let document_key = (owner.clone(), document.to_owned());
        let new_document = documents.insert(document_key);
        let retained = owners.get(&owner);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            vstd::std_specs::hash::lemma_hash_set_insert_ensures_if_obeys_deep_eq(
                &previous_documents, &documents, document_key, new_document,
            );
            vstd::std_specs::hash::lemma_hash_map_get_ensures_if_obeys_deep_eq(&owners, &owner, retained);
            assert(document_key.deep_view() == (source.owner_hash@, source.document_id@));
        }
        let retained = retained.copied();
        let zero = [0, 0, 0];
        let used = retained.unwrap_or(zero);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let before = baseline_prefix(sources@, index as int)->Ok_0;
            assert(owner@ == source.owner_hash@);
            assert(owners.deep_view() == before.owners);
            assert(zero@ =~= seq![0u64, 0u64, 0u64]);
            assert(used@ =~= used.deep_view());
            assert(retained is Some ==> retained->Some_0.deep_view() =~= retained->Some_0@);
            assert(used@ == if before.owners.contains_key(source.owner_hash@) {
                before.owners[source.owner_hash@]
            } else {
                seq![0u64, 0u64, 0u64]
            });
            assert(new_document == !before.documents.contains((source.owner_hash@, source.document_id@)));
        }
        let next = baseline_owner_delta(used, source.bytes, new_document);
        let next = match next {
            Ok(next) => next,
            Err(error) => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    let at = index as int;
                    let before = baseline_prefix(sources@, at)->Ok_0;
                    assert(baseline_extend(before, sources@[at]) == Err(error));
                    assert(baseline_refusal_at(sources@, at, error));
                }
                return Err(error);
            }
        };
        let _replaced = owners.insert(owner, next);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            vstd::std_specs::hash::lemma_hash_map_insert_ensures_if_obeys_deep_eq(
                &previous_owners, &owners, owner, next, _replaced,
            );
            let before = baseline_prefix(sources@, index as int)->Ok_0;
            assert(baseline_prefix(sources@, index as int + 1) == baseline_extend(before, *source)) by {
                reveal_with_fuel(baseline_prefix, 2);
            }
            let updated = baseline_extend(before, *source);
            assert(updated is Ok);
            assert(next@ =~= next.deep_view());
            assert(updated->Ok_0.owners[source.owner_hash@] =~= next@);
            assert(objects.deep_view() =~= updated->Ok_0.objects);
            assert(documents.deep_view() =~= updated->Ok_0.documents);
            assert(owners.deep_view() =~= updated->Ok_0.owners);
        }
        index += 1;
    }
    Ok(BaselineAccounting { documents, owners })
}

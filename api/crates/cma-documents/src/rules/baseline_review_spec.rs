verus! {
use crate::rules::activation_id_result;

pub open spec fn manifest_length_result(bytes: usize, result: Result<(), DocumentError>) -> bool {
    result == if bytes <= 33_554_432 { Ok(()) } else { Err(DocumentError::Capacity) }
}

pub open spec fn manifest_admission_result(version: u32, complete: bool, drained: bool, activation: Seq<u8>, objects: usize, result: Result<(), DocumentError>) -> bool {
    let compatible = version == 1 && complete && drained && activation_id_result(activation, true) && objects <= 100_000;
    result == if compatible { Ok(()) } else { Err(DocumentError::Invalid) }
}

pub open spec fn baseline_scan_result(count: usize, result: Result<(), DocumentError>) -> bool {
    result == if count <= 100_000 { Ok(()) } else { Err(DocumentError::Capacity) }
}

pub open spec fn baseline_duplicate_result(repeated: bool, result: Result<(), DocumentError>) -> bool {
    result == if repeated { Err(DocumentError::Invalid) } else { Ok(()) }
}

pub open spec fn baseline_reference_identity_result(owner: &str, id: &str, encoded_owner: Option<&str>, encoded_id: Option<&str>, result: Result<(), DocumentError>) -> bool {
    let matched = encoded_owner is Some && encoded_owner->Some_0@ == owner@
        && encoded_id is Some && encoded_id->Some_0@ == id@;
    result == if matched { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn inventory_binding_result(bound: Result<Option<&str>, DocumentError>, requested: &str, result: Result<(), DocumentError>) -> bool {
    let foreign = bound is Ok && bound->Ok_0 is Some && bound->Ok_0->Some_0@ != requested@;
    result == if bound is Err { Err(bound->Err_0) }
        else if foreign { Err(DocumentError::Conflict) }
        else { Ok(()) }
}

pub open spec fn baseline_resume_result(next_row: Option<usize>, rows: usize, result: Result<usize, DocumentError>) -> bool {
    let start = next_row.unwrap_or(0);
    result == if start <= rows { Ok(start) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn baseline_checkpoint_result(installed: usize, total: usize, result: bool) -> bool {
    result == (installed as int % 32 == 0 || installed == total)
}

pub open spec fn baseline_row_count_result(observed: u64, expected: u64, result: Result<(), DocumentError>) -> bool {
    result == if observed as int == expected as int + 1 { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn baseline_activation_write_result(matched: u64, result: Result<(), DocumentError>) -> bool {
    result == if matched == 1 { Ok(()) } else { Err(DocumentError::Conflict) }
}

pub open spec fn baseline_owner_delta_result(used: Seq<u64>, bytes: u64, new_document: bool, result: Result<[u64; 3], DocumentError>) -> bool {
    let document_total = used[0] as int + if new_document { 1int } else { 0int };
    let byte_total = used[1] as int + bytes as int;
    let object_total = used[2] as int + 1;
    let fits = document_total <= u64::MAX && byte_total <= u64::MAX && object_total <= u64::MAX;
    &&& (result is Ok) == fits
    &&& (result is Ok) ==> result->Ok_0@[0] as int == document_total
        && result->Ok_0@[1] as int == byte_total && result->Ok_0@[2] as int == object_total
    &&& !fits ==> result == Err(DocumentError::Capacity)
}

pub open spec fn baseline_history_result(schema: Option<i64>, count: usize, result: Result<(), DocumentError>) -> bool {
    let valid = schema == Some(1) && 1 <= count <= 256;
    result == if valid { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn baseline_source_result(
    requested: &super::DocumentSourceReservation, key: Option<&str>, expected_key: &str,
    observed: Option<&super::DocumentSourceReservation>, result: Result<(), DocumentError>,
) -> bool {
    let equal = observed is Some && observed->Some_0.owner_hash@ == requested.owner_hash@
        && observed->Some_0.document_id@ == requested.document_id@
        && observed->Some_0.sha256@ == requested.sha256@
        && observed->Some_0.bytes == requested.bytes;
    let valid = key is Some && key->Some_0@ == expected_key@ && equal;
    result == if valid { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn inventory_install_result(ready: bool, apply: bool, result: InventoryInstall) -> bool {
    &&& (result is Ready) == ready
    &&& (result is Install) == (!ready && apply)
    &&& (result is ValidateOnly) == (!ready && !apply)
}

pub open spec fn baseline_empty_ledger_result(existing: bool, result: Result<(), DocumentError>) -> bool {
    result == if existing { Err(DocumentError::Corrupt) } else { Ok(()) }
}

pub open spec fn baseline_activation_phase_result(phase: Option<&str>, result: bool) -> bool {
    result == (phase is Some && (phase->Some_0@ == "preparing"@ || phase->Some_0@ == "ready"@))
}

pub open spec fn baseline_reference_required_result(tombstone: Result<bool, DocumentError>, result: Result<bool, DocumentError>) -> bool {
    &&& (result == Ok(true)) == (tombstone == Ok(false))
    &&& (result == Ok(false)) == (tombstone == Ok(true))
    &&& tombstone is Err ==> result == tombstone
}

pub open spec fn baseline_activation_identity_result(
    activation: Option<&str>, phase: Option<&str>, requested: &str, result: Result<(), DocumentError>,
) -> bool {
    let same_activation = activation is Some && activation->Some_0@ == requested@;
    let resumable_phase = phase is Some && (phase->Some_0@ == "preparing"@ || phase->Some_0@ == "ready"@);
    result == if same_activation && resumable_phase { Ok(()) } else { Err(DocumentError::Conflict) }
}

pub open spec fn baseline_row_readback_result(exact: bool, result: Result<(), DocumentError>) -> bool {
    result == if exact { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn baseline_cli_status_result(
    state: Option<(Option<&str>, Option<i64>, Option<i64>)>,
    dry_run: bool,
    result: Result<BaselineCliStatus<'_>, &str>,
) -> bool {
    match state {
        None => result == Ok(BaselineCliStatus::Unprepared { dry_run }),
        Some((phase, installed, baseline)) => {
            let supported = phase is Some && (phase->Some_0@ == "preparing"@ || phase->Some_0@ == "ready"@);
            if supported {
                match result {
                    Ok(BaselineCliStatus::Prepared { phase: actual, dry_run: actual_dry_run, installed_rows, baseline_rows }) => {
                        actual@ == phase->Some_0@ && actual_dry_run == dry_run
                            && installed_rows == installed.unwrap_or(0) && baseline_rows == baseline.unwrap_or(0)
                    }
                    _ => false,
                }
            } else {
                result is Err && result->Err_0@ == "unsupported quota phase"@
            }
        },
    }
}

use vstd::std_specs::hash::{hash_map_inv, hash_set_inv};
broadcast use vstd::std_specs::hash::group_hash_axioms;

pub ghost struct BaselinePrefix {
    pub objects: Set<(Seq<char>, Seq<char>, Seq<char>)>,
    pub documents: Set<(Seq<char>, Seq<char>)>,
    pub owners: Map<Seq<char>, Seq<u64>>,
}

pub open spec fn baseline_snapshot(
    objects: &HashSet<(String, String, String)>,
    documents: &HashSet<(String, String)>,
    owners: &HashMap<String, [u64; 3]>,
) -> BaselinePrefix {
    BaselinePrefix {
        objects: objects.deep_view(),
        documents: documents.deep_view(),
        owners: owners.deep_view(),
    }
}

pub open spec fn baseline_extend(
    before: BaselinePrefix, source: super::DocumentSourceReservation,
) -> Result<BaselinePrefix, DocumentError> {
    let owner = source.owner_hash@;
    let document = (owner, source.document_id@);
    let object = (owner, source.document_id@, source.sha256@);
    let prior = if before.owners.contains_key(owner) { before.owners[owner] } else { seq![0u64, 0u64, 0u64] };
    let documents = prior[0] as int + if before.documents.contains(document) { 0int } else { 1int };
    let bytes = prior[1] as int + source.bytes as int;
    let objects = prior[2] as int + 1;
    if !super::checked_source_result(source, Ok(())) || before.objects.contains(object) {
        Err(DocumentError::Invalid)
    } else if documents > u64::MAX || bytes > u64::MAX || objects > u64::MAX {
        Err(DocumentError::Capacity)
    } else {
        Ok(BaselinePrefix {
            objects: before.objects.insert(object),
            documents: before.documents.insert(document),
            owners: before.owners.insert(owner, seq![documents as u64, bytes as u64, objects as u64]),
        })
    }
}

pub open spec fn baseline_prefix(
    sources: Seq<super::DocumentSourceReservation>, length: int,
) -> Result<BaselinePrefix, DocumentError>
    decreases length,
{
    if length <= 0 {
        Ok(BaselinePrefix { objects: Set::empty(), documents: Set::empty(), owners: Map::empty() })
    } else {
        match baseline_prefix(sources, length - 1) {
            Ok(before) => baseline_extend(before, sources[length - 1]),
            Err(error) => Err(error),
        }
    }
}

pub open spec fn baseline_accounting_invariant(
    sources: Seq<super::DocumentSourceReservation>,
    index: int,
    objects: &HashSet<(String, String, String)>,
    documents: &HashSet<(String, String)>,
    owners: &HashMap<String, [u64; 3]>,
) -> bool {
    &&& hash_set_inv(objects)
    &&& hash_set_inv(documents)
    &&& hash_map_inv(owners)
    &&& baseline_prefix(sources, index) == Ok(baseline_snapshot(objects, documents, owners))
}

pub open spec fn baseline_refusal_at(
    sources: Seq<super::DocumentSourceReservation>, index: int, error: DocumentError,
) -> bool {
    &&& 0 <= index < sources.len()
    &&& baseline_prefix(sources, index) is Ok
    &&& baseline_extend(baseline_prefix(sources, index)->Ok_0, sources[index]) == Err(error)
}

pub open spec fn baseline_accounting_result(
    sources: Seq<super::DocumentSourceReservation>, result: Result<BaselineAccounting, DocumentError>,
) -> bool {
    match result {
        Err(error) => exists|index: int| #[trigger] baseline_refusal_at(sources, index, error),
        Ok(accounting) => match baseline_prefix(sources, sources.len() as int) {
            Ok(expected) => accounting.documents.deep_view() == expected.documents
                && accounting.owners.deep_view() == expected.owners,
            Err(_) => false,
        },
    }
}
}

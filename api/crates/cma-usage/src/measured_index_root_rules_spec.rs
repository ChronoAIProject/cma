verus! {
pub open spec fn measured_index_select_generation_rule(
    generation: Option<i64>, version: Option<i64>, read: IndexedGenerationRead,
) -> bool {
    let accepted = generation.is_some() && generation.unwrap() >= 0;
    let number = generation.unwrap() as int;
    match read {
        IndexedGenerationRead::Legacy(selected) =>
            accepted && version == Some(1) && selected as int == number,
        IndexedGenerationRead::Sharded(selected) =>
            accepted && version == Some(2) && selected as int == number,
        IndexedGenerationRead::Corrupt => !accepted || (version != Some(1) && version != Some(2)),
    }
}

pub open spec fn measured_index_same_epoch_rule(
    envelope: u64, payload: u64, retained_floor: &str, local_floor: &str, same: bool,
) -> bool {
    same == (envelope == payload && retained_floor@ == local_floor@)
}

pub open spec fn measured_index_ready_generation_rule(
    generation: u64, ready: bool, selected: Option<u64>,
) -> bool {
    &&& (selected.is_some() == ready)
    &&& (selected.is_some() ==> selected.unwrap() == generation)
}

pub open spec fn measured_index_legacy_root_rule<L, S>(
    root: IndexedStoredRoot<L, S>, legacy: Option<L>,
) -> bool {
    &&& (legacy.is_some() == (root is Legacy))
    &&& (root matches IndexedStoredRoot::Legacy(value) ==> legacy == Some(value))
}

pub open spec fn measured_index_manifest_read_rule<T>(
    row: Option<T>, expected: Option<&str>, read: IndexedManifestRead<'_, T>,
) -> bool {
    match read {
        IndexedManifestRead::Open { row: original, digest } => row == Some(original) && expected == Some(digest),
        IndexedManifestRead::Empty => row.is_none() && expected.is_none(),
        IndexedManifestRead::Corrupt => row.is_some() != expected.is_some(),
    }
}

pub open spec fn measured_index_manifest_write_rule(
    id: &str, generation: u64, version: i64, previous: Option<&str>,
    write: IndexedManifestWrite<'_>,
) -> bool {
    match write {
        IndexedManifestWrite::Insert => previous.is_none(),
        IndexedManifestWrite::Replace {
            id: kept_id, generation: kept_generation, version: kept_version, previous: kept_digest
        } => kept_id@ == id@ && kept_generation == generation && kept_version == version
            && previous.is_some() && kept_digest@ == previous.unwrap()@,
    }
}

pub open spec fn measured_index_root_exists_rule<T>(root: Option<&T>, present: bool) -> bool {
    present == root.is_some()
}

pub open spec fn measured_index_root_error_rule<E>(observed: Option<E>, unavailable: E, selected: E) -> bool {
    &&& (observed.is_some() ==> observed.unwrap() == selected)
    &&& (observed.is_none() ==> selected == unavailable)
}
}

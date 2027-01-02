verus! {

pub open spec fn local_hit(id: &str, local: Local<'_>) -> bool {
    ||| local.current is Some && local.current->0@ == id@
    ||| local.pending is Some && local.pending->0@ == id@
}

pub open spec fn displaced_key(id: &str, local: Local<'_>) -> bool {
    !local_hit(id, local) && exists |i: int| 0 <= i < local.debt@.len()
        && (#[trigger] local.debt@[i])@ == id@
}

pub open spec fn in_scope(list: Inventory<'_>, row: Row<'_>) -> bool {
    row.owner@ == list.owner@ && row.sandbox@ == list.sandbox@
}

pub open spec fn valid_material(list: Inventory<'_>, m: Material<'_>) -> bool {
    in_scope(list, m.row) && m.same_source && m.matches_source is Some && m.matches_source->0
}

pub open spec fn clear_materials(list: Inventory<'_>, id: &str, n: int) -> bool {
    forall |i: int| 0 <= i < n ==> {
        let m = #[trigger] list.materials@[i];
        valid_material(list, m) && m.row.id@ != id@
    }
}

pub open spec fn clear_revocations(list: Inventory<'_>, id: &str, rows: Seq<Row<'_>>, n: int) -> bool {
    forall |i: int| 0 <= i < n ==> in_scope(list, #[trigger] rows[i]) && rows[i].id@ != id@
}

pub open spec fn custody_rule(id: &str, local: Local<'_>, inventory: Option<Inventory<'_>>, result: Custody) -> bool {
    if local_hit(id, local) {
        result is Named
    } else if displaced_key(id, local) {
        result is Displaced
    } else if inventory is None {
        result is ReadMaterials
    } else {
        let list = inventory->0;
        let materials = list.materials@;
        if !clear_materials(list, id, materials.len() as int) {
            exists |i: int| 0 <= i < materials.len() && clear_materials(list, id, i) && {
                let m = #[trigger] materials[i];
                if !in_scope(list, m.row) || !m.same_source {
                    result is BadMaterial
                } else if m.matches_source is None {
                    result == Custody::CheckSource(i as usize)
                } else if m.matches_source->0 {
                    m.row.id@ == id@ && result is Named
                } else {
                    result is BadMaterial
                }
            }
        } else if list.revocations is None {
            result is ReadRevocations
        } else {
            let rows = list.revocations->0@;
            if clear_revocations(list, id, rows, rows.len() as int) {
                result is Missing
            } else {
                exists |i: int| 0 <= i < rows.len() && clear_revocations(list, id, rows, i) && {
                    let row = #[trigger] rows[i];
                    if in_scope(list, row) { row.id@ == id@ && result is Named }
                    else { result is BadRevocation }
                }
            }
        }
    }
}


pub open spec fn issuance_digit(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn issuance_digest_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (bytes.len() == 64
        && forall |i: int| 0 <= i < bytes.len() ==> issuance_digit(#[trigger] bytes[i]))
}

#[verifier::prophetic]
pub open spec fn one_mint_answer<'a, F: FnOnce(&'a [u8]) -> bool>(bytes: Seq<u8>, parse: F) -> bool {
    seq![109u8, 105u8, 110u8, 116u8, 95u8].is_prefix_of(bytes) ==> {
        let tail = bytes.skip(5);
        &&& forall |suffix: &'a [u8]| suffix@ == tail ==> #[trigger] parse.requires((suffix,))
        &&& forall |suffix: &'a [u8], answer: bool| suffix@ == tail ==>
            (#[trigger] parse.ensures((suffix,), answer) <==> !parse.ensures((suffix,), !answer))
        &&& forall |left: &'a [u8], right: &'a [u8], a: bool, b: bool|
            left@ == tail && right@ == left@ && #[trigger] parse.ensures((left,), a)
                && #[trigger] parse.ensures((right,), b) ==> a == b
    }
}

#[verifier::prophetic]
pub open spec fn issuance_mint_rule<'a, F: FnOnce(&'a [u8]) -> bool>(
    bytes: Seq<u8>, parse: F, result: bool,
) -> bool {
    if seq![109u8, 105u8, 110u8, 116u8, 95u8].is_prefix_of(bytes) {
        exists |suffix: &'a [u8]| #[trigger] parse.ensures((suffix,), result) && suffix@ == bytes.skip(5)
    } else {
        issuance_digest_rule(bytes, result)
    }
}

pub open spec fn material_matches_rule(
    authority: Option<MaterialKind>, has_route: bool, valid_route: Option<bool>,
    digest_matches: Option<bool>, result: SourceCheck,
) -> bool {
    let kind = authority->0;
    let managed = kind is Managed || kind is ManagedConnection;
    if authority is None || (has_route && !managed) {
        result is Reject
    } else if has_route && valid_route is None {
        result is CheckRoute
    } else if managed {
        if !has_route || valid_route->0 { result is Accept } else { result is Reject }
    } else if digest_matches is Some {
        if digest_matches->0 { result is Accept } else { result is Reject }
    } else if kind is Binding {
        result is CompareProviderId
    } else {
        result is CompareSuppliedDigest
    }
}

pub open spec fn material_authority_rule(
    source: MaterialSource, id: Seq<u8>, version: i64, expiry: &str, result: Option<MaterialKind>,
) -> bool {
    let prefixed = seq![112u8,114u8,111u8,118u8,105u8,100u8,101u8,100u8,45u8].is_prefix_of(id);
    let supplied = prefixed && version == 1 && expiry@.len() == 0;
    match source {
        MaterialSource::Managed =>
            result == (if expiry@.len() > 0 { Some(MaterialKind::Managed) } else { None }),
        MaterialSource::ManagedConnection =>
            result == (if expiry@.len() > 0 { Some(MaterialKind::ManagedConnection) } else { None }),
        MaterialSource::Binding { valid_id, endpoint } =>
            if valid_id && (endpoint is None || (1 <= (endpoint->0).0 <= 4096
                && !(endpoint->0).1 && !(endpoint->0).2)) && supplied {
                (result is None || result->0 is Binding) && issuance_digest_rule(id.skip(9), result is Some)
            } else { result is None },
        MaterialSource::Provided(hash) =>
            if supplied && id.skip(9) == hash@ {
                (result is None || result->0 is Provided) && issuance_digest_rule(hash@, result is Some)
            } else { result is None },
    }
}

pub open spec fn owned_material_rule(
    actual: (&str, &str), expected: (&str, &str), same: Option<bool>,
    source: Option<bool>, connection: Option<bool>, result: Ownership,
) -> bool {
    if actual.0@ != expected.0@ || actual.1@ != expected.1@ { result is Refuse }
    else if same is None { result is CompareSources }
    else if !same->0 { result is Refuse }
    else if source is None { result is CheckSource }
    else if !source->0 { result is Refuse }
    else if connection is None { result is CheckConnection }
    else if connection->0 { result is Accept }
    else { result is Refuse }
}

pub open spec fn connection_rule(f: Connection, valid: Option<bool>, result: Option<bool>) -> bool {
    let paired = f.selected is Some && f.route_id is Some
        && (f.selected->0).0@ == f.github@ && (f.selected->0).1@ == f.route_id->0@;
    let repository = (f.required is None && f.attached is None)
        || (f.required is Some && f.attached is Some && (f.required->0).0@ == (f.attached->0).0@
            && (f.required->0).1 == (f.attached->0).1);
    if paired && valid is None { result is None }
    else { result == Some((f.selected is None && f.route_id is None) || (paired && valid->0 && repository)) }
}

pub open spec fn generation_floor_rule(revision: Option<u64>, last_grant: Option<u64>, floor: u64) -> bool {
    floor == (if revision is Some { revision->0 }
        else if last_grant is Some { last_grant->0 }
        else { 0 })
}

pub open spec fn issuance_reference_rule(
    selected: Option<&str>, original: Option<&[u8; 32]>, revision: Option<u64>,
    last_grant: Option<u64>, generation: u64, consent: Option<&[u8; 32]>, result: Reference,
) -> bool {
    if selected is None || original is None {
        result is Absent
    } else {
        exists |floor: u64| #[trigger] generation_floor_rule(revision, last_grant, floor) && {
            if generation <= floor { result is Absent }
            else if consent is None { result is HashConsent }
            else if original->0@ =~= consent->0@ { result == Reference::Selected(selected->0) }
            else { result is Absent }
        }
    }
}

pub open spec fn revival_rule<S, T, C>(
    source: &S, services: &[T], selection: Option<&C>, revision: Option<u64>,
    last_grant: Option<u64>, generation: u64, result: Revival<S, T, C>,
) -> bool {
    result.generation == generation
        && result.scope.0 == source && result.scope.1 == services && result.scope.2 == selection
        && generation_floor_rule(revision, last_grant, result.scope.3)
}

}

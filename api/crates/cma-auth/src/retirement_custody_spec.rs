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
    kind: MaterialKind, accepts: bool, has_route: bool, valid_route: Option<bool>,
    digest_matches: Option<bool>, result: SourceCheck,
) -> bool {
    let managed = kind is Managed || kind is ManagedConnection;
    if !accepts || (has_route && !managed) {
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

}

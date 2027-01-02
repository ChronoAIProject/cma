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

}

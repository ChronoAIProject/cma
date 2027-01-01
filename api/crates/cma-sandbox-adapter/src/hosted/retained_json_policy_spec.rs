verus! {

pub open spec fn retained_json_payload_rule(bytes: usize, result: bool) -> bool {
    result <==> bytes <= 4_194_304
}

pub open spec fn retained_json_scratch_rule(bytes: usize, result: Option<usize>) -> bool {
    let total = 3 * bytes as int + 1024;
    match result {
        Some(size) => size as int == total,
        None => total > usize::MAX as int,
    }
}

pub open spec fn retained_json_string_rule(bytes: usize, result: Option<usize>) -> bool {
    let total = 2 * bytes as int + 1024;
    match result {
        Some(size) => size as int == total,
        None => total > usize::MAX as int,
    }
}

pub open spec fn retained_json_tree_rule(bytes: usize, nodes: usize, result: Option<usize>) -> bool {
    let total = 2 * bytes as int + 1024 + 1024 * nodes as int;
    match result {
        Some(size) => size as int == total,
        None => total > usize::MAX as int,
    }
}

pub open spec fn retained_json_nodes_rule(nodes: usize, result: Option<usize>) -> bool {
    let total = 1024 * nodes as int;
    match result {
        Some(size) => size as int == total,
        None => total > usize::MAX as int,
    }
}

pub open spec fn retained_json_sharing_rule(legacy: bool, result: bool) -> bool {
    result <==> !legacy
}

pub open spec fn retained_json_visible_rule<T>(selected: bool, root: &T, field: Option<&T>, null: &T, result: &T) -> bool {
    result == if selected { if field is Some { field->Some_0 } else { null } } else { root }
}


pub open spec fn retained_json_preparation_rule<R>(
    storage: Option<R>, result: JsonPreparation<R>,
) -> bool {
    match storage {
        Some(reservation) => result == JsonPreparation::Admitted(reservation),
        None => result is Legacy,
    }
}

}

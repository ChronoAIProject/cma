use cma_usage::{append_projection_rows, projection_identity, projection_row_bytes, push_projection_row, IdentityField, ProjectionRow};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_projection_identity(kind: &str) {
    let (prefix, fields) = projection_identity("contributor");
    assert(fields@[0] == IdentityField::Text("report_id")); // checks projection_identity_rule as projection_identity with check_projection_identity in projection_budget::bson_projection_identity_preserves_exact_legacy_identities
    assert(prefix@ == "z"@);
    assert(fields@ =~= seq![
        IdentityField::Text("report_id"),
        IdentityField::Int64("generation"),
        IdentityField::Kind("kind"),
        IdentityField::Int64("metric"),
        IdentityField::Text("series"),
        IdentityField::Int64("chunk"),
    ]);
    let (prefix, _) = projection_identity("Contributor");
    assert(prefix@ == "p"@);
    let (prefix, fields) = projection_identity(kind);
    assert((prefix@ == "z"@) <==> (kind@ == "contributor"@));
    assert((prefix@ == "p"@) <==> (kind@ != "contributor"@));
    assert(fields@[1] == IdentityField::Int64("generation"));
    assert(fields@[4] == IdentityField::Text("series"));
}

pub fn check_projection_push(limit: usize, payload: u8, size: usize) {
    let mut budget = 7;
    let mut rows = Vec::new();
    let accepted = push_projection_row(&mut budget, &mut rows, ProjectionRow { encoded_bytes: 7, row: 1u8 }, 9u8);
    assert(accepted == Ok(()) && budget == 0 && rows@.len() == 1 && rows@[0].row == 1); // checks projection_push_rule as push_projection_row with check_projection_push in projection_budget::bson_projection_budget_counts_encoded_bytes_and_refuses_without_mutation
    let refused = push_projection_row(&mut budget, &mut rows, ProjectionRow { encoded_bytes: 1, row: 2u8 }, 9u8);
    assert(refused == Err(9u8) && budget == 0 && rows@.len() == 1 && rows@[0].row == 1);

    let mut budget = limit;
    let mut rows = Vec::new();
    let selected = push_projection_row(&mut budget, &mut rows, ProjectionRow { encoded_bytes: size, row: payload }, 9u8);
    assert((selected == Ok(())) <==> size <= limit);
    assert(selected == Ok(()) ==> budget as int + size as int == limit as int
        && rows@.len() == 1 && rows@[0].row == payload && rows@[0].encoded_bytes == size);
    assert(selected == Err(9u8) ==> budget == limit && rows@.len() == 0);
}

pub fn check_projection_append(limit: usize, mut rows: Vec<ProjectionRow<u8>>, incoming: Vec<ProjectionRow<u8>>) {
    let mut budget = 8;
    let mut destination = Vec::new();
    destination.push(ProjectionRow { encoded_bytes: 5, row: 1u8 });
    let mut next = Vec::new();
    next.push(ProjectionRow { encoded_bytes: 2, row: 2u8 });
    next.push(ProjectionRow { encoded_bytes: 6, row: 3u8 });
    proof { reveal_with_fuel(projection_row_bytes, 3); }
    let accepted = append_projection_rows(&mut budget, &mut destination, next, 9u8);
    assert(accepted == Ok(()) && budget == 0 && destination@.len() == 3 && destination@[0].row == 1 && destination@[1].row == 2 && destination@[2].row == 3); // checks projection_append_rule as append_projection_rows with check_projection_append in projection_budget::bson_projection_append_is_atomic_at_the_byte_limit
    let mut extra = Vec::new();
    extra.push(ProjectionRow { encoded_bytes: 1, row: 4u8 });
    let refused = append_projection_rows(&mut budget, &mut destination, extra, 9u8);
    assert(refused == Err(9u8) && budget == 0 && destination@.len() == 3 && destination@[2].row == 3);

    let mut budget = limit;
    let ghost prior = rows@;
    let ghost supplied = incoming@;
    let accepted = append_projection_rows(&mut budget, &mut rows, incoming, 9u8);
    assert((accepted == Ok(())) <==> projection_row_bytes(supplied) <= limit as nat);
    assert(accepted == Ok(()) ==> rows@ =~= prior + supplied);
    assert(accepted == Ok(()) ==> budget as nat + projection_row_bytes(supplied) == limit as nat);
    assert(accepted == Err(9u8) ==> budget == limit && rows@ =~= prior);
}

}

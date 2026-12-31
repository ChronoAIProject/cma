use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn projection_identity_rule(
    kind: &str, prefix: &str, fields: Seq<IdentityField>,
) -> bool {
    &&& (kind@ == "contributor"@ ==> prefix@ == "z"@)
    &&& (kind@ != "contributor"@ ==> prefix@ == "p"@)
    &&& fields =~= seq![
        IdentityField::Text("report_id"),
        IdentityField::Int64("generation"),
        IdentityField::Kind("kind"),
        IdentityField::Int64("metric"),
        IdentityField::Text("series"),
        IdentityField::Int64("chunk"),
    ]
}

pub open spec fn projection_row_bytes<T>(rows: Seq<ProjectionRow<T>>) -> nat
    decreases rows.len(),
{
    if rows.len() == 0 {
        0
    } else {
        projection_row_bytes(rows.drop_last()) + rows.last().encoded_bytes as nat
    }
}

pub open spec fn projection_byte_balance(limit: usize, spent: nat, left: Option<usize>) -> bool {
    match left {
        Some(bytes) => spent + bytes as nat == limit as nat,
        None => spent > limit as nat,
    }
}

pub open spec fn projection_push_rule<T, E>(
    before: usize, after: usize, prior: Seq<ProjectionRow<T>>, next: Seq<ProjectionRow<T>>,
    incoming: ProjectionRow<T>, exhausted: E, result: Result<(), E>,
) -> bool {
    let fits = incoming.encoded_bytes <= before;
    &&& fits ==> result == Ok(()) && after as int == before as int - incoming.encoded_bytes as int
        && next =~= prior.push(incoming)
    &&& !fits ==> result == Err(exhausted) && after == before && next =~= prior
}

pub open spec fn projection_append_rule<T, E>(
    before: usize, after: usize, prior: Seq<ProjectionRow<T>>, next: Seq<ProjectionRow<T>>,
    incoming: Seq<ProjectionRow<T>>, exhausted: E, result: Result<(), E>,
) -> bool {
    let spent = projection_row_bytes(incoming);
    let fits = spent <= before as nat;
    &&& fits ==> result == Ok(()) && after as nat + spent == before as nat && next =~= prior + incoming
    &&& !fits ==> result == Err(exhausted) && after == before && next =~= prior
}

}

verus! {

pub open spec fn delete_finality_shape_rule(
    kind: Option<&str>, fields: usize, sandbox_fence: Option<i64>, shape: FinalityShape,
) -> bool {
    let tag = match kind {
        Some(kind) => Some(kind@),
        None => None,
    };
    let undispatched = tag == Some("undispatched"@);
    let offline = tag == Some("offline"@);
    let admitted_offline = fields == 2 && (sandbox_fence matches Some(fence) && fence >= 1);
    match shape {
        FinalityShape::Undispatched => undispatched && fields == 1,
        FinalityShape::Offline => offline && admitted_offline,
        FinalityShape::Provider => !undispatched && !offline,
        FinalityShape::Refused => (undispatched && fields != 1) || (offline && !admitted_offline),
    }
}

}

verus! {

pub open spec fn codex_filesystem_paths_rule(
    owner_access: bool,
    before: Seq<String>,
    after: Seq<String>,
) -> bool {
    if owner_access {
        after =~= before
    } else {
        let length = before.len() as int;
        after.len() == length + 2
            && after.take(length) =~= before
            && after[length]@ == ".codex/auth.json"@
            && after[length + 1]@ == "cma/.codex/auth.json"@
    }
}

}

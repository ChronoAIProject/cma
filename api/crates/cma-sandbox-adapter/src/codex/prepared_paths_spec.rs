verus! {

pub open spec fn codex_prepared_home_rule(root: &str, slot: &str, path: Seq<char>) -> bool {
    path =~= root@ + "/"@ + slot@ + "/home"@
}

pub open spec fn codex_home_binding_rule(root: &str, slot: &str, home: &str, allowed: bool) -> bool {
    allowed == (home@ =~= root@ + "/"@ + slot@ + "/home"@)
}

}

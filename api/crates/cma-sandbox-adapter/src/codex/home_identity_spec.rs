verus! {

pub open spec fn codex_home_byte(value: u8) -> bool {
    48 <= value <= 57 || 65 <= value <= 90 || 97 <= value <= 122 || value == 45 || value == 95
}

pub open spec fn codex_home_component_rule(bytes: &[u8], allowed: bool) -> bool {
    allowed == (bytes@.len() > 0 && forall |i: int| 0 <= i < bytes@.len() ==> codex_home_byte(#[trigger] bytes@[i]))
}

pub open spec fn codex_digest_byte(value: u8) -> bool {
    48 <= value <= 57 || 65 <= value <= 70 || 97 <= value <= 102
}

pub open spec fn codex_skill_digest_rule(bytes: &[u8], allowed: bool) -> bool {
    allowed == (bytes@.len() == 64 && forall |i: int| 0 <= i < bytes@.len() ==> codex_digest_byte(#[trigger] bytes@[i]))
}

pub open spec fn codex_worktree_shape_rule(parts: &[&str], allowed: bool) -> bool {
    let normal = |name: &str| name@.len() > 0 && name@ != "."@ && name@ != ".."@;
    allowed == (parts@.len() == 6
        && (parts@[0]@, parts@[1]@, parts@[2]@, parts@[4]@) == (""@, "home"@, "cma"@, ".worktrees"@)
        && normal(parts@[3]) && normal(parts@[5]))
}

}

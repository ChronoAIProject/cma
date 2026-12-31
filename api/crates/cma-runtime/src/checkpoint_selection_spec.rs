use crate::filesystem_rules::path_window;

verus! {

pub open spec fn checkpoint_root_rule(directory: bool, symlink: bool, allowed: bool) -> bool {
    &&& (allowed ==> directory)
    &&& (allowed ==> !symlink)
    &&& (directory && !symlink ==> allowed)
}

pub open spec fn checkpoint_path_has_prefix(relative: Seq<PathPart<'_>>, prefix: Seq<PathPart<'_>>) -> bool {
    path_window(relative, 0, prefix, 0, prefix.len() as int)
}

pub open spec fn checkpoint_entry_selection_rule(
    relative: &[PathPart<'_>], exclusions: Seq<Vec<PathPart<'_>>>, entries: usize,
    selected: CheckpointSelection,
) -> bool {
    let skip = checkpoint_path_has_prefix(relative@, seq![PathPart::Normal(b".cma"), PathPart::Normal(b"preparing")])
        || checkpoint_path_has_prefix(relative@, seq![PathPart::Normal(b".cma"), PathPart::Normal(b"removing")])
        || (exists|i: int| 0 <= i < exclusions.len() && checkpoint_path_has_prefix(relative@, (#[trigger] exclusions[i])@));
    &&& ((selected is Skip) <==> skip)
    &&& (selected is TooMany ==> entries >= 500_000)
    &&& (selected is TooMany ==> !skip)
    &&& (!skip && entries >= 500_000 ==> selected is TooMany)
    &&& ((selected is Inspect) <==> (!skip && entries < 500_000))
}

pub open spec fn checkpoint_observed_kind_rule(dir: bool, file: bool, link: bool, kind: ObservedCheckpointKind) -> bool {
    &&& ((kind is Directory) <==> dir)
    &&& (kind is File ==> !dir && file)
    &&& (!dir && !link && file ==> kind is File)
    &&& (!dir && link && file ==> kind is File)
    &&& ((kind is Symlink) <==> (!dir && !file && link))
    &&& ((kind is Unsupported) <==> (!dir && !file && !link))
}

pub open spec fn checkpoint_target_rule(root: &[PathPart<'_>], normalized: Option<&[PathPart<'_>]>, allowed: bool) -> bool {
    &&& (allowed ==> normalized is Some)
    &&& (allowed && normalized is Some ==> checkpoint_path_has_prefix(normalized->Some_0@, root@))
    &&& (normalized is Some && checkpoint_path_has_prefix(normalized->Some_0@, root@) ==> allowed)
}

}

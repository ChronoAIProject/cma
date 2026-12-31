use crate::enforcement::same_bytes;
use crate::ledger_descriptor::descriptor_path_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn publication_layout_rule<Path>(
    staged: bool, committed: bool, published: bool, stage: Path, live: Path,
    step: PublicationStep<Path>,
) -> bool {
    let recoverable = staged != published && !(staged && committed);
    &&& (step is Hold <==> !recoverable)
    &&& (step is InspectTemporary <==> recoverable && (staged || committed))
    &&& (step is InspectDatabase <==> recoverable && published && !committed)
    &&& (step is InspectTemporary && staged ==> step == PublicationStep::InspectTemporary(stage))
    &&& (step is InspectTemporary && published ==> step == PublicationStep::InspectTemporary(live))
    &&& (step is InspectDatabase ==> step == PublicationStep::InspectDatabase(live))
}

pub open spec fn publication_entry_rule(name: Seq<u8>, allowed: Seq<&str>) -> bool {
    exists |i: int| 0 <= i < allowed.len() && same_bytes(name, #[trigger] allowed[i].spec_bytes())
}

pub open spec fn publication_consumption_rule<Path>(
    path: Path, observed: Seq<u8>, intended: Seq<u8>, result: Option<Path>,
) -> bool {
    &&& result.is_some() <==> same_bytes(observed, intended)
    &&& result.is_some() ==> result == Some(path)
}

pub open spec fn conversion_manifest_rule(
    observed: Seq<u8>, target: Seq<u8>, result: ConversionManifestStep,
) -> bool {
    let prefix = crate::enforcement::matches_at(target, observed, 0);
    &&& (result is Hold <==> !prefix)
    &&& (result is Keep <==> same_bytes(observed, target))
    &&& (result is RestorePrefix <==> prefix && observed.len() < target.len())
}

pub open spec fn publication_barrier_rule(
    observed: bool, committed: bool, step: PublicationBarrier,
) -> bool {
    &&& (step is VerifyExisting <==> observed)
    &&& (step is HoldMissing <==> committed && !observed)
    &&& (step is AwaitPublication <==> !observed && !committed)
}

pub open spec fn publication_digest_rule(retained: Option<&[u8]>, observed: Option<&[u8]>) -> bool {
    !retained.is_some() || (observed.is_some()
        && same_bytes(retained.unwrap()@, observed.unwrap()@))
}

pub open spec fn conversion_recovery_rule<Path>(
    retired: bool, staged: bool, live: bool, old_path: Path, stage_path: Path, live_path: Path,
    manifest: Seq<u8>, target: Seq<u8>, plan: ConversionRecovery<Path>,
) -> bool {
    let committed = same_bytes(manifest, target);
    let stable = retired && !staged && live;
    let before_predecessor_rename = !retired && staged && live;
    let before_target_rename = retired && staged && !live;
    let pending = !committed && (stable || before_predecessor_rename || before_target_rename);
    &&& (plan is InspectTemporary <==> committed && stable)
    &&& (plan is VerifyPredecessor <==> pending)
    &&& (plan is Hold <==> !(committed && stable) && !pending)
    &&& match plan {
        ConversionRecovery::Hold => true,
        ConversionRecovery::InspectTemporary { source, target } =>
            source == old_path && target == live_path,
        ConversionRecovery::VerifyPredecessor(paths) => {
            &&& (retired ==> paths.source == old_path && paths.retire_source_to.is_none())
            &&& (!retired ==> paths.source == live_path && paths.retire_source_to == Some(old_path))
            &&& (staged ==> paths.target == stage_path && paths.publish_target_to == Some(live_path))
            &&& (!staged ==> paths.target == live_path && paths.publish_target_to.is_none())
        },
    }
}

pub open spec fn conversion_intent_paths_rule<Path>(
    published: bool, temporary: Path, destination: Path, paths: Option<(Path, Path)>,
) -> bool {
    &&& (paths.is_none() <==> published)
    &&& (paths.is_some() ==> paths.unwrap() == (temporary, destination))
}

pub open spec fn publication_descriptor_rule(
    observed: &PublicationDescriptor<'_>, expected: &PublicationDescriptor<'_>,
) -> bool {
    let sources_match = match (observed.predecessor, expected.predecessor) {
        (Some(left), Some(right)) => left.0 == right.0 && same_bytes(left.1@, right.1@),
        _ => observed.predecessor.is_none() && expected.predecessor.is_none(),
    };
    &&& (observed.version, observed.born, observed.pages)
        == (expected.version, expected.born, expected.pages)
    &&& same_bytes(observed.store@, expected.store@)
    &&& same_bytes(observed.sandbox@, expected.sandbox@)
    &&& same_bytes(observed.home@, expected.home@)
    &&& same_bytes(observed.admission@, expected.admission@)
    &&& descriptor_path_rule(observed.state_root@, expected.state_root@)
    &&& descriptor_path_rule(observed.home_root@, expected.home_root@)
    &&& descriptor_path_rule(observed.transfer_root@, expected.transfer_root@)
    &&& sources_match
}

pub open spec fn observed_publication_entry_rule<Path>(
    present: bool, path: Path, entry: PublicationEntry<Path>,
) -> bool {
    &&& (entry is Existing <==> present)
    &&& (entry is Existing ==> entry == PublicationEntry::Existing(path))
    &&& (entry is Missing ==> entry == PublicationEntry::Missing(path))
}

}

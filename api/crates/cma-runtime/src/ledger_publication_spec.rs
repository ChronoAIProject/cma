use crate::enforcement::same_bytes;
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

}

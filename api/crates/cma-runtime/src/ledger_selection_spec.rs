use crate::enforcement::same_bytes;

verus! {

pub open spec fn guard_writer_rule(observed: [(u64, u64); 3], held: (u64, u64)) -> bool {
    observed@[2] == held
}

pub open spec fn guard_inode_set_rule(observed: [(u64, u64); 3], original: [(u64, u64); 3]) -> bool {
    forall |i: int| 0 <= i < 3 ==> #[trigger] observed@[i] == original@[i]
}

pub open spec fn guard_opening_rule(
    store: Option<&[u8]>, original: &[u8], previous: u64, born: u64,
    configured: u64, action: GuardOpening,
) -> bool {
    let recognized = store.is_some() && same_bytes(store.unwrap()@, original@) && born <= previous <= configured;
    &&& (action is Hold <==> !recognized)
    &&& (action is VerifyExisting <==> recognized && previous == configured)
    &&& (action is PublishSuccessor <==> recognized && previous < configured)
}


pub open spec fn guard_path_metadata_rule(
    slot: usize, is_directory: bool, is_file: bool, links: u64,
) -> bool {
    (slot == 0 && is_directory) || (slot != 0 && is_file && links == 1)
}

pub open spec fn selection_route_rule(
    probe: SelectionProbe, present: bool, route: SelectionRoute,
) -> bool {
    &&& (route is ResumeConversion <==> present && probe is Conversion)
    &&& (route is ResumeFresh <==> present && probe is Fresh)
    &&& (route is OpenRetained <==> present && probe is Manifest)
    &&& (route is RecoverAborted <==> present && probe is Lock)
    &&& (route is InspectUnpublished <==> !present && probe is Lock)
    &&& (route is Inspect <==> !present && !(probe is Lock))
    &&& (route is Inspect && probe is Conversion ==> route == SelectionRoute::Inspect(SelectionProbe::Fresh))
    &&& (route is Inspect && probe is Fresh ==> route == SelectionRoute::Inspect(SelectionProbe::Manifest))
    &&& (route is Inspect && probe is Manifest ==> route == SelectionRoute::Inspect(SelectionProbe::Lock))
}

pub open spec fn ledger_open_rule<Descriptor, Writer, Pending>(
    descriptor: Option<Descriptor>, writer: Option<Writer>, pending: Option<Pending>,
    fresh: bool, action: LedgerOpen<Descriptor, Writer, Pending>,
) -> bool {
    &&& (action is Hold <==> descriptor.is_some() && writer.is_none())
    &&& (action is Retained <==> descriptor.is_some() && writer.is_some())
    &&& (action is Fresh <==> descriptor.is_none() && fresh)
    &&& (action is Legacy <==> descriptor.is_none() && !fresh)
    &&& (action is Retained ==> action == LedgerOpen::Retained(
        descriptor.unwrap(), writer.unwrap(), pending))
    &&& (action is Fresh ==> action == LedgerOpen::Fresh(writer))
}


pub open spec fn selection_probe_name_rule(probe: SelectionProbe, name: &str) -> bool {
    &&& (probe is Conversion ==> name@ =~= ".mutation-ledger-ring.conversion.json"@)
    &&& (probe is Fresh ==> name@ =~= ".mutation-ledger-v2.fresh.json"@)
    &&& (probe is Manifest ==> name@ =~= "mutation-ledger-v2.current.json"@)
    &&& (probe is Lock ==> name@ =~= "mutation-ledger-v2.lock"@)
}

pub open spec fn unpublished_step_rule(
    observation: UnpublishedObservation, next: UnpublishedStep,
) -> bool {
    &&& (next is InspectBinding <==> observation == UnpublishedObservation::HomeAssigned(true))
    &&& (next is InspectTransfer <==> observation == UnpublishedObservation::BindingPresent(false))
    &&& (next is InspectState <==> observation == UnpublishedObservation::TransferEmpty(true))
    &&& (next is Legacy <==>
            observation == UnpublishedObservation::HomeAssigned(false)
         || observation == UnpublishedObservation::BindingPresent(true)
         || observation == UnpublishedObservation::TransferEmpty(false))
}

pub open spec fn retained_version_rule(version: u8) -> bool {
    version != 4u8
}

pub open spec fn retained_device_difference_rule(previous: Option<u64>, observed: u64) -> bool {
    previous.is_some() && previous != Some(observed)
}

}

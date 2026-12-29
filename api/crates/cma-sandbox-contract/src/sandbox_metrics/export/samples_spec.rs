verus! {

pub open spec fn export_reading_rule(
    from: u64, to: u64, timestamp: u64, bits: Option<u64>,
) -> bool {
    &&& from <= timestamp <= to
    &&& match bits {
        None => true,
        Some(value) => value as int <= 0x7fef_ffff_ffff_ffff
            || value as int == 0x8000_0000_0000_0000,
    }
}

pub open spec fn export_raw_reading(bits: Option<u64>, result: Result<u64, ()>) -> bool {
    match result {
        Ok(value) => bits == Some(value),
        Err(()) => bits is None,
    }
}

pub open spec fn export_duplicate_values(mode: SampleMode, first: Option<u64>, next: Option<u64>) -> bool {
    first == next || (mode is Reporting && match (first, next) {
        (Some(left), Some(right)) =>
            (left == 0 || left == 0x8000_0000_0000_0000u64)
                && (right == 0 || right == 0x8000_0000_0000_0000u64),
        _ => false,
    })
}

pub open spec fn export_sample_step(
    mode: SampleMode,
    first: ExportSample,
    next: ExportSample,
    result: Result<bool, ()>,
) -> bool {
    let agree = export_duplicate_values(mode, first.1, next.1);
    match result {
        Ok(keep) => if keep {
            first.0 != next.0
        } else {
            first.0 == next.0 && agree
        },
        Err(()) => first.0 == next.0 && !agree,
    }
}

pub open spec fn export_previous_sample(samples: Seq<ExportSample>, read: int) -> Option<ExportSample> {
    if read == 0 { None } else { Some(samples[read - 1]) }
}

pub open spec fn unread_export_samples(
    original: Seq<ExportSample>, working: Seq<ExportSample>, read: int,
) -> bool {
    forall |i: int| read <= i < original.len() ==> #[trigger] working[i] == original[i]
}

pub open spec fn export_sample_prefix_agrees(samples: Seq<ExportSample>, mode: SampleMode, read: int) -> bool {
    forall |i: int| 1 <= i < read ==> {
        let first = samples[i - 1];
        let next = #[trigger] samples[i];
        first.0 != next.0 || export_duplicate_values(mode, first.1, next.1)
    }
}

pub open spec fn export_run_heads(samples: Seq<ExportSample>, count: nat) -> Seq<ExportSample>
    decreases count
{
    if count == 0 {
        seq![]
    } else {
        let last = count as int - 1;
        let earlier = export_run_heads(samples, last as nat);
        if last == 0 || samples[last - 1].0 != samples[last].0 {
            earlier.push(samples[last])
        } else {
            earlier
        }
    }
}

// The compactor writes only the retained run heads. The entire remaining
// suffix of the original slice stays intact, including on the first conflict.
pub open spec fn compacted_prefix(
    before: Seq<ExportSample>, after: Seq<ExportSample>, read: nat,
) -> bool {
    let heads = export_run_heads(before, read);
    &&& after.len() == before.len()
    &&& after.take(heads.len() as int) =~= heads
    &&& unread_export_samples(before, after, heads.len() as int)
}

pub open spec fn export_compaction_rule(
    before: Seq<ExportSample>, mode: SampleMode, after: Seq<ExportSample>, result: Option<usize>,
) -> bool {
    let count = before.len() as int;
    match result {
        Some(kept) => export_sample_prefix_agrees(before, mode, count)
            && kept == export_run_heads(before, before.len()).len()
            && compacted_prefix(before, after, before.len()),
        None => exists |read: int| {
            &&& 1 <= read < count
            &&& export_sample_prefix_agrees(before, mode, read)
            &&& before[read - 1].0 == (#[trigger] before[read]).0
            &&& !export_duplicate_values(mode, before[read - 1].1, before[read].1)
            &&& compacted_prefix(before, after, read as nat)
        },
    }
}

}

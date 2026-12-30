use cma_core_store::queued_interrupt_promotion::rules::*;
use vstd::prelude::*;

verus! {
    fn presence(request: Option<u64>, saved: Option<u64>) {
        let pair = sidecar(Some(7u64), Some(11u64));
        assert(pair == Sidecar::Check(7u64, 11u64)); // checks queued_promotion_sidecar_rule with queued_interrupt_promotion_client::presence in queued_interrupt_promotion::promotion_requires_matching_sidecar_presence
        let mismatch = sidecar(None::<u64>, Some(11u64));
        assert(mismatch == Sidecar::Conflict);
        if let Sidecar::Check(received, retained) = sidecar(request, saved) {
            assert(request == Some(received) && saved == Some(retained));
        }
    }

    fn lineage(expected: ExpectedSource, saved: RetainedSource) {
        let first = Source {response: "res", command: "cmd", revision: 7};
        let changed = Source {response: "res", command: "cmd", revision: 8};
        let mismatch = source_identity(ExpectedSource(first), RetainedSource(changed));
        assert(!mismatch); // checks queued_promotion_identity_rule with queued_interrupt_promotion_client::lineage in queued_interrupt_promotion::retained_promotion_requires_the_exact_source_coordinates
        let equal = source_identity(ExpectedSource(first), RetainedSource(first));
        assert(equal);
        let e = expected.0;
        let r = saved.0;
        if source_identity(expected, saved) {
            assert(e.response@ == r.response@ && e.command@ == r.command@);
            assert(e.revision == r.revision);
        }
    }

    fn source(read: Option<u64>, saved: bool) {
        let missing = source_read(None::<u64>, true);
        assert(missing == SourceRead::MissingRetained); // checks queued_promotion_source_rule with queued_interrupt_promotion_client::source in queued_interrupt_promotion::missing_retained_source_is_distinct_from_missing_fresh_source
        let current = source_read(Some(7u64), false);
        assert(current == SourceRead::Fresh(7u64));
        if let SourceRead::Retained(row) = source_read(read, saved) {
            assert(saved && read == Some(row));
        }
    }
}

pub mod checked_snapshot {
    pub use crate::snapshot::frame_startup_event;
    pub use crate::snapshot_rules::{
        add_registry_row, complete_registry_bound, complete_row_bound, dependency_allowed, event_fits, frame_event, framed_event_length,
        map_published_snapshot, partition_rows, registry_names_distinct, row_value_bound, ValueSize,
    };
    use crate::observation::Row;
    use vstd::prelude::*;

    verus! {

    pub open spec fn rows_with_effect(rows: Seq<Row>, effect: bool) -> Seq<Row>
        decreases rows.len(),
    {
        if rows.len() == 0 {
            Seq::empty()
        } else if rows.last().effect == effect {
            rows_with_effect(rows.drop_last(), effect).push(rows.last())
        } else {
            rows_with_effect(rows.drop_last(), effect)
        }
    }

    pub open spec fn row_sequence(actual: Seq<&Row>, expected: Seq<Row>) -> bool {
        &&& actual.len() == expected.len()
        &&& forall |i: int| 0 <= i < actual.len() ==> *#[trigger] actual[i] == expected[i]
    }

    pub open spec fn row_partition_rule(rows: Seq<Row>, effects: Seq<&Row>, settings: Seq<&Row>) -> bool {
        &&& row_sequence(effects, rows_with_effect(rows, true))
        &&& row_sequence(settings, rows_with_effect(rows, false))
    }

    pub open spec fn dependency_rule(same_name: bool, registered: bool, allowed: bool) -> bool {
        !allowed == (same_name || !registered)
    }

    pub open spec fn distinct_rule(unique: usize, descriptors: usize, allowed: bool) -> bool {
        !allowed == (unique < descriptors || unique > descriptors)
    }

    pub open spec fn registry_size_rule(total: usize, row: usize, next: Option<usize>) -> bool {
        let combined = total as int + row as int;
        if combined <= usize::MAX {
            next is Some && next->Some_0 as int == combined
        } else {
            next is None
        }
    }

    pub open spec fn event_size_rule(payload: usize, framing: usize, allowed: bool) -> bool {
        allowed == (payload as int + framing as int <= 196608)
    }

    pub open spec fn framed_length_rule(
        payload: usize, framing: usize, length: Option<usize>,
    ) -> bool {
        let bytes = payload as int + framing as int;
        if bytes <= 196608 {
            length is Some && length->Some_0 as int == bytes
        } else {
            length is None
        }
    }

    pub open spec fn framing_rule(prefix: Seq<u8>, payload: Seq<u8>, suffix: Seq<u8>, frame: Seq<u8>) -> bool {
        frame =~= prefix + payload + suffix
    }

    pub open spec fn startup_event_rule(payload: Seq<u8>, event: Option<Vec<u8>>) -> bool {
        let prefix = br#"{"event":"effective_config","level":"INFO","target":"cma_effective_config","payload":"#@;
        let suffix = b"}\n"@;
        let line = prefix + payload + suffix;
        if line.len() <= 196608 {
            event is Some && event->Some_0@ =~= line
        } else {
            event is None
        }
    }

    #[verifier::prophetic]
    pub open spec fn publication_projection_available<T, P, F: FnOnce(T) -> P>(
        publication: Option<T>, project: F,
    ) -> bool {
        match publication {
            Some(value) => project.requires((value,)),
            None => true,
        }
    }

    #[verifier::prophetic]
    pub open spec fn publication_projection_rule<T, P, F: FnOnce(T) -> P>(
        publication: Option<T>, project: F, result: Option<P>,
    ) -> bool {
        match publication {
            Some(value) => result is Some && project.ensures((value,), result->Some_0),
            None => result is None,
        }
    }

    pub open spec fn value_size_rule(protected: bool, kind: ValueSize, bytes: usize) -> bool {
        bytes == if protected {
            10usize
        } else {
            match kind {
                ValueSize::Origin => 255usize,
                ValueSize::OriginList => 2066usize,
                ValueSize::Other => 40usize,
            }
        }
    }

    pub open spec fn row_bound_rule(name: usize, kind: usize, value: usize, dependencies: usize, bound: Option<usize>) -> bool {
        let total = 210 + 2 * name as int + kind as int + value as int + dependencies as int;
        bound == if total <= usize::MAX { Some(total as usize) } else { None }
    }

    pub open spec fn row_size_sum(rows: Seq<usize>, end: int) -> int
        decreases end,
    {
        if end <= 0 { 0 } else { row_size_sum(rows, end - 1) + rows[end - 1] as int }
    }

    pub open spec fn registry_bound_rule(rows: Seq<usize>, bound: Option<usize>) -> bool {
        let total = 1024 + row_size_sum(rows, rows.len() as int);
        bound == if total <= 196608 { Some(total as usize) } else { None }
    }


    }
}

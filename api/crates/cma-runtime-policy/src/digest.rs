//! Byte streams for the registry and the scoped snapshot digest.

use crate::{
    registry::{failure_tag, scope_tag, ACTIVE_CATALOG},
    RuntimeSwitchKey, Scope,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("digest_spec.rs");

/// The byte stream assembled for one digest invocation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ByteSink(pub Vec<u8>);

impl ByteSink {
    // Rule — Append exactly this fragment after the original stream.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures appended(written(old(self)), written(final(self)), bytes@),
    ))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn append(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
}

// Rule — Append the original catalog row as four tab-separated fields and a newline.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures registry_record_appended(written(old(sink)), written(final(sink)), key),
))]
pub fn write_registry_record(sink: &mut ByteSink, key: RuntimeSwitchKey) {
    let row = key.spec();
    sink.append(row.name.as_bytes());
    sink.append(&[9]);
    sink.append(scope_tag(row.owner).as_bytes());
    sink.append(&[9]);
    sink.append(if row.default { b"true" } else { b"false" });
    sink.append(&[9]);
    sink.append(failure_tag(row.failure).as_bytes());
    sink.append(&[10]);
}

// Rule — Append the registry domain and the complete active catalog in its declaration order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures registry_stream(written(old(sink)), written(final(sink))),
))]
pub fn write_registry(sink: &mut ByteSink) {
    let keys = ACTIVE_CATALOG;
    sink.append(b"cma-runtime-switch-registry-v1\n");
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= keys.len(),
            keys@ =~= crate::registry::active_catalog(),
            written(sink) =~= written(old(sink)) + registry_header() + registry_records(keys@, index as int),
        decreases keys.len() - index
    ))]
    while index < keys.len() {
        write_registry_record(sink, keys[index]);
        index += 1;
    }
}

// Rule — Append the wire name and one raw Boolean byte for each original entry.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures projection_record_appended(written(old(sink)), written(final(sink)), entry),
))]
pub fn write_projection_record(sink: &mut ByteSink, entry: (RuntimeSwitchKey, bool)) {
    sink.append(entry.0.spec().name.as_bytes());
    sink.append(&[entry.1 as u8]);
}

// Rule — Append the projection domain, the scope, the defaults digest and the supplied entries in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures projection_stream(written(old(sink)), written(final(sink)), scope, defaults, entries@),
))]
pub fn write_projection(
    sink: &mut ByteSink,
    scope: Scope,
    defaults: &str,
    entries: &[(RuntimeSwitchKey, bool)],
) {
    sink.append(b"cma-runtime-switch-projection-v1\n");
    sink.append(scope_tag(scope).as_bytes());
    sink.append(defaults.as_bytes());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= entries.len(),
            written(sink) =~= written(old(sink)) + projection_header(scope, defaults) + projection_records(entries@, index as int),
        decreases entries.len() - index
    ))]
    while index < entries.len() {
        write_projection_record(sink, entries[index]);
        index += 1;
    }
}

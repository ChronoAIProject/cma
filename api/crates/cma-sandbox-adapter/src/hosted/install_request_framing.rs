//! Byte framing for the retained Hosted prepared install request identity.

use cma_runtime_wire::byte_sink::{append_u32, append_u64, field_u32, ByteSink};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("install_request_framing_spec.rs");

// Rule — Stream the original install domain, both deadlines, the output bound,
// the saturated command count and every original command in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures hosted_install_request_framing_rule(old(sink).written(), final(sink).written(), timeout, total_timeout, output_limit, commands@),
))]
pub fn encode_install_request(
    sink: &mut impl ByteSink,
    timeout: u64,
    total_timeout: u64,
    output_limit: u32,
    commands: &[String],
) {
    sink.append(b"chrono.install.request.v2\0");
    append_u64(sink, timeout);
    append_u64(sink, total_timeout);
    append_u32(sink, output_limit);
    let count = if commands.len() > u32::MAX as usize {
        u32::MAX
    } else {
        commands.len() as u32
    };
    append_u32(sink, count);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= commands.len(),
            count == install_command_count(commands@),
            sink.written() =~= old(sink).written() + install_header(timeout, total_timeout, output_limit, commands@) + install_command_prefix(commands@, index as nat),
        decreases commands.len() - index,
    ))]
    while index < commands.len() {
        field_u32(sink, commands[index].as_str());
        index += 1;
    }
}

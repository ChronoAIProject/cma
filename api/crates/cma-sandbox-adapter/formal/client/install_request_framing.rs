use cma_runtime_wire::byte_sink::{be_u32, be_u64, framed_u32, ByteSink};
use cma_sandbox_adapter::install_request_framing::{encode_install_request, install_command_prefix};
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_install_request_framing(sink: &mut impl ByteSink, commands: &[String])
    requires commands@.len() == 2,
{
    let ghost before = sink.written();
    encode_install_request(sink, 17, 29, 33, commands);
    reveal_with_fuel(install_command_prefix, 3);
    let ghost expected = before + b"chrono.install.request.v2\0"@
        + be_u64(17) + be_u64(29) + be_u32(33) + be_u32(2)
        + framed_u32(encode_utf8(commands@[0]@)) + framed_u32(encode_utf8(commands@[1]@));
    assert(sink.written() =~= expected); // checks hosted_install_request_framing_rule with check_install_request_framing in control_correlation_policy::install_request_frames_every_original_field
}

}

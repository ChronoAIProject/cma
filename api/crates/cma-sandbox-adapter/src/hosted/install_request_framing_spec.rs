use cma_runtime_wire::byte_sink::{be_u32, be_u64, framed_u32};
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn install_command_count(commands: Seq<String>) -> u32 {
    if commands.len() > u32::MAX { u32::MAX } else { commands.len() as u32 }
}

pub open spec fn install_command_prefix(commands: Seq<String>, count: nat) -> Seq<u8>
    decreases count
{
    if count == 0 { Seq::empty() }
    else { install_command_prefix(commands, (count - 1) as nat) + framed_u32(encode_utf8(commands[count - 1]@)) }
}

pub open spec fn install_header(timeout: u64, total_timeout: u64, output_limit: u32, commands: Seq<String>) -> Seq<u8> {
    b"chrono.install.request.v2\0"@ + be_u64(timeout) + be_u64(total_timeout)
        + be_u32(output_limit) + be_u32(install_command_count(commands))
}

pub open spec fn hosted_install_request_framing_rule(before: Seq<u8>, after: Seq<u8>, timeout: u64, total_timeout: u64, output_limit: u32, commands: Seq<String>) -> bool {
    after =~= before + install_header(timeout, total_timeout, output_limit, commands)
        + install_command_prefix(commands, commands.len())
}
}

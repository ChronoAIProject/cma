use cma_runtime_wire::wire::{RequestFrame, WireOperation};
use vstd::prelude::*;

verus! {

pub fn check_wire_frame_operation(frame: &RequestFrame) {
    let tag = frame.operation();
    let ghost correct = {
        &&& (frame is BrowserControl) == (tag is BrowserControl)
        &&& (frame is Browser) == (tag is Browser)
        &&& (frame is UploadAgentAttachment) == (tag is UploadAgentAttachment)
        &&& (frame is ListAgentFiles) == (tag is ListAgentFiles)
        &&& (frame is ReadAgentFile) == (tag is ReadAgentFile)
        &&& (frame is WriteAgentFile) == (tag is WriteAgentFile)
        &&& (frame is DeleteAgentFile) == (tag is DeleteAgentFile)
        &&& (frame is RenameAgentFile) == (tag is RenameAgentFile)
        &&& (frame is CacheSkillArchive) == (tag is CacheSkillArchive)
        &&& (frame is RuntimeStatus) == (tag is RuntimeStatus)
        &&& (frame is PreparedAgentStatus) == (tag is PreparedAgentStatus)
        &&& (frame is ToolProxyStatus) == (tag is ToolProxyStatus)
        &&& (frame is Resources) == (tag is Resources)
    };
    assert(correct); // checks wire_frame_operation with operation_client::check_wire_frame_operation in wire_operation::typed_operation_tags_keep_the_native_serde_spelling
}

}

verus! {

pub open spec fn wire_frame_operation(frame: &RequestFrame, result: WireOperation) -> bool {
    match result {
        WireOperation::BrowserControl => frame is BrowserControl,
        WireOperation::Browser => frame is Browser,
        WireOperation::UploadAgentAttachment => frame is UploadAgentAttachment,
        WireOperation::ListAgentFiles => frame is ListAgentFiles,
        WireOperation::ReadAgentFile => frame is ReadAgentFile,
        WireOperation::WriteAgentFile => frame is WriteAgentFile,
        WireOperation::DeleteAgentFile => frame is DeleteAgentFile,
        WireOperation::RenameAgentFile => frame is RenameAgentFile,
        WireOperation::CacheSkillArchive => frame is CacheSkillArchive,
        WireOperation::RuntimeStatus => frame is RuntimeStatus,
        WireOperation::PreparedAgentStatus => frame is PreparedAgentStatus,
        WireOperation::ToolProxyStatus => frame is ToolProxyStatus,
        WireOperation::Resources => frame is Resources,
    }
}

}

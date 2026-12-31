use crate::enforcement::same_bytes;

verus! {

pub open spec fn attachment_home_config_rule<T>(parts: [Option<&[u8]>; 4], identity: &Option<T>, allowed: bool) -> bool {
    let root = parts@[0];
    let home = parts@[1];
    let user = parts@[2];
    allowed <==> (
        identity is Some && parts@[3] is None
        && (root matches Some(bytes) && same_bytes(bytes@, b"/"@))
        && (home matches Some(bytes) && same_bytes(bytes@, b"home"@))
        && (user matches Some(bytes) && same_bytes(bytes@, b"cma"@))
    )
}

pub open spec fn attachment_mount_row_rule(fields: [Option<&str>; 5], mounted: bool) -> bool {
    let field = fields@[4];
    mounted <==> (field matches Some(path) && path@ == "/home"@)
}

pub open spec fn attachment_upload_gate_rule<E>(validation: Result<(), E>, next: Result<(), &str>) -> bool {
    &&& (next is Ok) <==> (validation is Ok)
    &&& next matches Err(detail) ==> detail@ == "attachment metadata or content is invalid"@
}

pub open spec fn attachment_destination_rule(agent: &str, parts: [&str; 2]) -> bool {
    &&& parts@[0]@ == "attachments"@
    &&& parts@[1]@ == agent@
}

pub open spec fn attachment_replay_rule<T, E>(observed: Result<Option<T>, E>, next: AttachmentReplay<T, E>) -> bool {
    &&& (next is CreateStage) <==> observed == Ok(None)
    &&& next matches AttachmentReplay::Return(receipt) ==> observed == Ok(Some(receipt))
    &&& next matches AttachmentReplay::Refuse(error) ==> observed == Err(error)
}

pub open spec fn attachment_stage_files_rule(payload: &str, content: &[u8], record: &[u8], files: [(&str, &[u8]); 2]) -> bool {
    &&& files@[0].0@ == payload@
    &&& files@[0].1@ == content@
    &&& files@[1].0@ == ".cma-upload.json"@
    &&& files@[1].1@ == record@
}

pub open spec fn attachment_publish_effects_rule(stage: &str, destination: &str, effects: [AttachmentPublishEffect<'_>; 2]) -> bool {
    &&& effects@[0] is SyncStage
    &&& effects@[1] matches AttachmentPublishEffect::Rename { from, to } && from@ == stage@ && to@ == destination@
}

pub open spec fn attachment_readback_rule<T, E>(mode: AttachmentReadMode, observed: Result<Option<T>, E>, finalized: Result<T, AttachmentReadError<E>>) -> bool {
    &&& finalized matches Ok(receipt) ==> observed == Ok(Some(receipt))
    &&& finalized matches Err(AttachmentReadError::Read(error)) ==> observed == Err(error)
    &&& finalized matches Err(AttachmentReadError::Missing(text)) ==> {
        &&& observed == Ok(None)
        &&& (mode is Published) ==> text@ == "attachment publication disappeared"@
        &&& (mode is Concurrent) ==> text@ == "attachment publication conflicts"@
    }
}

pub open spec fn attachment_mkdir_rule(status: i64, kind: u32, occupied: u32, next: AttachmentMkdir) -> bool {
    &&& (next is SyncParent) <==> status == 0
    &&& (next is UseExisting) <==> status != 0 && kind == occupied
}

pub open spec fn attachment_open_stage_rule(status: i64, stage: &str, name: Option<&str>) -> bool {
    &&& (name is Some) <==> status == 0
    &&& name matches Some(found) ==> found@ == stage@
}

pub open spec fn attachment_stage_prefix_rule(boot: &str, attachment: &str, parts: [&str; 4]) -> bool {
    &&& parts@[0]@ == ".upload-"@
    &&& parts@[1]@ == boot@
    &&& parts@[2]@ == "-"@
    &&& parts@[3]@ == attachment@
}

pub open spec fn attachment_record_rule(sandbox: &str, agent: &str, attachment: &str, name: &str, media: &str, size: u64, sha256: &str, fields: AttachmentRecordFields<'_>) -> bool {
    &&& fields.schema == 1
    &&& fields.sandbox@ == sandbox@
    &&& fields.agent@ == agent@
    &&& fields.attachment@ == attachment@
    &&& fields.name@ == name@
    &&& fields.media@ == media@
    &&& fields.size == size
    &&& fields.sha256@ == sha256@
}

pub open spec fn attachment_payload_open_rule(write: i32, create: i32, exclusive: i32, open: (i32, u16)) -> bool {
    &&& open.0 == write | (create | exclusive)
    &&& open.1 == 384
}

pub open spec fn attachment_file_effects_rule(content: &[u8], effects: [AttachmentWriteEffect<'_>; 2]) -> bool {
    &&& effects@[0] matches AttachmentWriteEffect::Write(bytes) && bytes@ == content@
    &&& effects@[1] is SyncFile
}

pub open spec fn attachment_open_directory_rule<T, E>(role: AttachmentDirectoryRole, observed: Result<T, E>, opened: Result<T, &str>) -> bool {
    &&& (opened is Err) <==> observed is Err
    &&& opened matches Ok(file) ==> (observed matches Ok(original) && file == original)
    &&& opened matches Err(detail) ==> {
        &&& (role is Home) ==> detail@ == "attachment home is not a real directory"@
        &&& (role is Child) ==> detail@ == "attachment directory is missing or linked"@
    }
}

}

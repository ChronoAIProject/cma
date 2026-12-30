use cma_conversation_service::media_continuations::attachment_path;

verus! {

pub fn receipt_preserves_component_order(agent: &str, upload: &str, name: &str) {
    let observed = attachment_path(agent, upload, name);
    let exact = attachment_path("agt_a", "att_upload", "sample.wav");
    let reversed = attachment_path("att_upload", "agt_a", "sample.wav");
    proof {
        reveal_strlit("/home/attachments/");
        reveal_strlit("/");
        reveal_strlit("agt_a");
        reveal_strlit("att_upload");
        reveal_strlit("sample.wav");
        reveal_strlit("/home/attachments/agt_a/att_upload/sample.wav");
        assert("/home/attachments/"@.len() == 18);
        assert(("/home/attachments/"@ + "agt_a"@ + "/"@ + "att_upload"@ + "/"@ + "sample.wav"@) =~= "/home/attachments/agt_a/att_upload/sample.wav"@);
        assert(("/home/attachments/"@ + "agt_a"@ + "/"@ + "att_upload"@ + "/"@ + "sample.wav"@)[19] == 'g');
        assert(("/home/attachments/"@ + "att_upload"@ + "/"@ + "agt_a"@ + "/"@ + "sample.wav"@)[19] == 't');
    }
    assert(observed@.len() == 20 + agent@.len() + upload@.len() + name@.len() && (exact@ =~= "/home/attachments/agt_a/att_upload/sample.wav"@) && exact@[19] == 'g' && reversed@[19] == 't'); // checks attachment_path_rule with receipt_preserves_component_order in media_upload_receipt_renders_the_exact_stored_path
}

} // verus!

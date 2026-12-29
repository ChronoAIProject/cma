use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {
pub open spec fn observation_address_rule(value: &str) -> AddressCheck {
    if value@ == "about:blank"@ {
        AddressCheck::Blank
    } else if value.spec_bytes().len() > 8192 {
        AddressCheck::Refuse
    } else {
        AddressCheck::Parse
    }
}

pub open spec fn browser_origin_rule(scheme: &str, origin: &str, address: &str) -> bool {
    (scheme@ == "http"@ || scheme@ == "https"@) && address@ == origin@
}

pub open spec fn observation_fields_rule(value: &BrowserObservation) -> bool {
    &&& (value.min_interval_ms, value.fresh_for_ms, value.max_frame_bytes, value.max_observers)
        == (1000, 3000, 262144, 16)
    &&& value.observers <= value.max_observers
    &&& (value.location@ == "Blank page"@ || value.location@ == "Local page"@ || value.location@ == "Web page"@)
    &&& (value.state is Live ==> value.frame.is_some() && value.context_id.is_some())
}

pub open spec fn observation_frame_rule(frame: &BrowserFrame) -> bool {
    &&& frame.sequence > 0
    &&& (frame.width, frame.height, frame.media_type@) == (1280, 720, "image/jpeg"@)
    &&& encode_utf8(frame.captured_at@).len() <= 32
    &&& encode_utf8(frame.data@).len() <= 349528
}

pub open spec fn observation_jpeg_rule(bytes: Seq<u8>) -> bool {
    &&& 3 <= bytes.len() <= 262144
    &&& bytes.take(3) =~= seq![255u8, 216u8, 255u8]
}
}

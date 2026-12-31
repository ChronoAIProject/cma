use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn idle_bootstrap_image_rule(image: Seq<u8>, result: bool) -> bool {
    let suffix = b"@sha256:3c5bccfabe8d20bd1fb5900cbfb2958878a316d75cfd1d186bcbfcf91c6fbf28"@;
    result <==> image.len() >= suffix.len() &&
        forall |i: int| 0 <= i < suffix.len() ==> image[image.len() - suffix.len() + i] == #[trigger] suffix[i]
}

pub open spec fn idle_bootstrap_state_rule(started: bool, waiting: bool, terminated: bool, restarts: i32, last_exit: Option<(Option<&str>, i32, bool)>, result: bool) -> bool {
    result <==> started && !waiting && !terminated && restarts > 0
        && last_exit.is_some() && last_exit.unwrap().0.is_some()
        && last_exit.unwrap().0.unwrap()@ == "Error"@
        && last_exit.unwrap().1 == 2 && last_exit.unwrap().2
}

pub open spec fn idle_bootstrap_container_id_rule(length: usize, result: bool) -> bool {
    result <==> 0 < length && length <= 512
}

pub open spec fn idle_bootstrap_status_rule(observed: Option<&str>, result: bool) -> bool {
    result <==> observed.is_some() && observed.unwrap()@ == "idle"@
}

pub open spec fn idle_bootstrap_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn idle_bootstrap_proof_rule(version: u32, ticks: u64, binary: Seq<char>, process: Seq<u8>, result: bool) -> bool {
    result <==> {
        &&& version == 1
        &&& ticks > 0
        &&& binary == "5a39d8c147fb9061e85831aa5fc7f42c405374719c4bc6d040e94dd2f997939b"@
        &&& process.len() == 64
        &&& forall |i: int| 0 <= i < 64 ==> idle_bootstrap_hex(#[trigger] process[i])
    }
}

}

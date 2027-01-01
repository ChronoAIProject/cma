verus! {
    pub open spec fn pinned_renewal_challenge_rule(
        installed: SandboxReceiverLease,
        startup_eligible: bool,
        remaining_ms: u64,
        startup_floor_ms: u64,
        result: Option<bool>,
    ) -> bool {
        let covered = startup_eligible && remaining_ms >= startup_floor_ms;
        &&& (result == Some(false) <==> installed is Standard)
        &&& (result == Some(true) <==> installed is Startup && covered)
        &&& (result is None <==> installed is Startup && !covered)
    }

    pub open spec fn renewal_window_result(
        start_ns: u64,
        receipt_ns: u64,
        now_ns: u64,
        previous_ns: u64,
        grant_ns: u64,
        advertised_ms: u64,
        result: Option<u64>,
    ) -> bool {
        let lifetime = advertised_ms as int * 1_000_000;
        let local_expiry = start_ns as int + lifetime;
        let latest_runtime_expiry = receipt_ns as int + lifetime;
        if (advertised_ms == 1_000 || advertised_ms == 3_000)
            && start_ns <= receipt_ns <= now_ns
            && now_ns < previous_ns
            && now_ns < local_expiry
            && latest_runtime_expiry < grant_ns
        {
            result == Some(local_expiry as u64)
        } else {
            result.is_none()
        }
    }

    pub open spec fn renewal_lead_rule(lease: SandboxReceiverLease, result: u64) -> bool {
        match lease {
            SandboxReceiverLease::Standard => result == 667,
            SandboxReceiverLease::Startup => result == 2_000,
        }
    }

    pub open spec fn pinned_receiver_offer_rule(
        opted_in: bool, advertised_ms: u64, installed: SandboxReceiverLease, result: bool,
    ) -> bool {
        match installed {
            SandboxReceiverLease::Standard => result == (advertised_ms == 1_000),
            SandboxReceiverLease::Startup => result == (opted_in && advertised_ms == 3_000),
        }
    }
}

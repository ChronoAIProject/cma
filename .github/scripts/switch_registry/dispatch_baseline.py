"""Reviewed legacy adapters and the Rust workspace that can consume them.

The workspace digest covers downstream source and file membership. Each
adapter digest also guards its mapped inputs and direct references, with
descriptor families checked separately against source declarations.
"""

# Review source and membership changes with the mapping's input list before
# refreshing this digest with legacy_scope.workspace_digest.
LEGACY_SCOPE_DIGEST = "3cf414f9944da52317e332d53c9d50adbe67106e05185a004b42a82158084021"

ADAPTERS = {
    (
        "api/crates/cma-am-auth/src/service_config.rs",
        "from_lookup",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "2fdff9bdbb236e72233df07b951120faeeb954d1ec5de40fa3c0bf79c20a5fd2",
    (
        "api/crates/cma-effective-config/src/lookup.rs",
        "names_with_prefix",
        "6a8b3d93b10539ca08d450f4ff25d881fd524d0447c309c575e953d6ebe15697",
    ): "3d3b91b340d2a1cd241692f8423d9e99ab6e0c97be8feac1be669218243b8adb",
    (
        "api/crates/cma-effective-config/src/lookup.rs",
        "native",
        "beaa82b2a480cf190744231074f5b1fe588d7f20f9b61f03563ba0d063b1213a",
    ): "9bd6245231990dd32349568696684fa3b2b8b8efd24096079bd238daf5299f4b",
    (
        "api/crates/cma-effective-config/src/lookup.rs",
        "unicode",
        "bd9471ce5d40904f08ee5c8eb15e28ff8ba8a8612bb9824dc336ac1571cb713c",
    ): "894b79ee1bc4bb37ee4fdcc225fbe91a05cfbab484aa4f088d77732ca47e5926",
    (
        "api/crates/cma-service-auth/src/mongodb_authority.rs",
        "from_env",
        "b170099c7ee7e198e3076c95ada2a6943ff2144b1b3c90a1bbf24aae3625b815",
    ): "72d52f00ddbaeef15f311d6523eecad138455c0586a92ced67b8bcc4bdab5faa",
    (
        "api/crates/cma/src/config/activity.rs",
        "boolean",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "302160c52e3b8cf65c89aab1f3b903ea7ffd5d5f56441c035457cc84d9910ccd",
    (
        "api/crates/cma/src/config/creation_outcomes.rs",
        "from_lookup",
        "53b75b4ff1be4194e6aca20711634624c54b08fbdd35b4bf780a14aebbeaa7f5",
    ): "ae389ee61a3e568c41c61b3c2adb2ccc2ff2a49fa97b72f4e5277d82fbc5dcf8",
    (
        "api/crates/cma/src/config/creation_outcomes.rs",
        "from_lookup",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "ae389ee61a3e568c41c61b3c2adb2ccc2ff2a49fa97b72f4e5277d82fbc5dcf8",
    (
        "api/crates/cma/src/config/creation_outcomes.rs",
        "writer_epoch",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "04ef9c7472e941a4815339714753a91612f4513b923c2888d7345c6be39a9daa",
    (
        "api/crates/cma/src/config/feature_switches.rs",
        "env_names",
        "6a8b3d93b10539ca08d450f4ff25d881fd524d0447c309c575e953d6ebe15697",
    ): "de6fb80b9c9f356240496493d9717cf58147f0480390aa723a2d9fa50eb597af",
    (
        "api/crates/cma/src/config/feature_switches.rs",
        "with_observation",
        "68a498c6f75ab20a270c8befb117dbe49bf4dbec2824b5fc433eb1b5ac18d286",
    ): "a4ee346708beeb90aa800e4ef24b4857ec370583efbf766d96d12998ed1d9bd4",
    (
        "api/crates/cma/src/config/feature_switches.rs",
        "with_observation",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "a4ee346708beeb90aa800e4ef24b4857ec370583efbf766d96d12998ed1d9bd4",
    (
        "api/crates/cma/src/config/features/gates.rs",
        "flag",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "60baf6e16ec19477a429e70316700ac5e34fe6216e34cc091bbc9988c0d7739b",
    (
        "api/crates/cma/src/config/features/home_backup.rs",
        "number",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "d344643a3fff62206006cbc3b74199d5d63e351aad9c3e0c73246f69b985c756",
    (
        "api/crates/cma/src/config/home.rs",
        "native_from_lookup",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "aa0ab89bbade5002b254a8d59836f0ac30cb12f4929faebe44b2940a7cfb1c70",
    (
        "api/crates/cma/src/config/home.rs",
        "read_policy",
        "6ddeb211c2acc46bb98a641eac950cb869bd19042ec9d4b59396313d6573f15c",
    ): "5a553390a71b7f5ccb1253ae5fda9c56d0f4bdfd0f371235f1fa3b72d435c93d",
    (
        "api/crates/cma/src/config/home.rs",
        "read_policy",
        "8728893b03307c2016ddf1d708e81838cf92f4f4f8033bb6d5eda067016dda20",
    ): "5a553390a71b7f5ccb1253ae5fda9c56d0f4bdfd0f371235f1fa3b72d435c93d",
    (
        "api/crates/cma/src/config/home.rs",
        "read_policy",
        "e3f5be2ac947f0cfe6087cc5c42bf3bbd8a867edd92d73b347235cdde64266f3",
    ): "5a553390a71b7f5ccb1253ae5fda9c56d0f4bdfd0f371235f1fa3b72d435c93d",
    (
        "api/crates/cma/src/config/home.rs",
        "read_policy",
        "ef707a75c32d5ff9fb7e8973901f3d1cad92a6e44c80e77117087fa1c3f52f24",
    ): "5a553390a71b7f5ccb1253ae5fda9c56d0f4bdfd0f371235f1fa3b72d435c93d",
    (
        "api/crates/cma/src/config/quiet_output.rs",
        "bound",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "784c9e4d5fcbbba568f2589f522308ec1d77e5a5fe2a33523fc0af36f80a1a5b",
    (
        "api/crates/cma/src/config/report_views.rs",
        "boolean",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "4dbc3807520bcb68ae6b1f711092c74bd58de4f205b586c4660297aa7dfca725",
    (
        "api/crates/cma/src/config/report_views.rs",
        "number",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "c3360bc6f4c5eb9d6f4b5e526ab64a29c14aa9f6b06b0a432e9e4adf06da6ddc",
    (
        "api/crates/cma/src/config/repository_runtime_images.rs",
        "with_observation",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "955120a0ba949a845711edee81312ca00aa1877dbac20d50676aea7afe456f20",
    (
        "api/crates/cma/src/config/runtime/canary.rs",
        "from_lookup_keys",
        "76361f454cc613d68be627552032bcbeae2b78d9a0154d72d4b740463b2a372d",
    ): "d4188c43fa09fcef027d3fdd4a06722341533b0a524bf718f5c7aea6a517fb46",
    (
        "api/crates/cma/src/config/runtime/canary.rs",
        "from_lookup_keys",
        "816cdeafd5eb6c262396949b944f86bd18c1336d671444f791080a8a778d04eb",
    ): "d4188c43fa09fcef027d3fdd4a06722341533b0a524bf718f5c7aea6a517fb46",
    (
        "api/crates/cma/src/config/runtime/pool_rollout.rs",
        "from_lookup",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "db32fbdad0f122172f7c04be6359bec58bb0f1e67d335e39fa549a7ab460f335",
    (
        "api/crates/cma/src/config/runtime_capacity.rs",
        "number",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "9a2ab3d5b118b03d2dff23a41cadeaa37b2cacbfd57db72b42c2a5909b22a808",
    (
        "api/crates/cma/src/config/sandbox_billing.rs",
        "with_credentials",
        "6479293315fcde67b8df4a8fb40a0af61778b1a1a696ddc71ec1c231aa2797e5",
    ): "195b08828db3316a429b9007df07278dd6aaad4dbddf7bd5c2c819f85f5e8b6a",
    (
        "api/crates/cma/src/config/sandbox_billing.rs",
        "with_credentials",
        "e864915c3c73f384e6c3f8e1ee3d81d0b07b9bf2d56739edc717380a1cc68599",
    ): "195b08828db3316a429b9007df07278dd6aaad4dbddf7bd5c2c819f85f5e8b6a",
    (
        "api/crates/cma/src/config/sandbox_billing.rs",
        "with_credentials",
        "fa34447c5112a4ea8741cddcfcd1bf67987eea684f0da2cc65b61c3b8a22034d",
    ): "195b08828db3316a429b9007df07278dd6aaad4dbddf7bd5c2c819f85f5e8b6a",
    (
        "api/crates/cma/src/config/sandbox_metrics.rs",
        "value",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "f28f52dc194bbd2a9b41c5b896a62d8416ae81562585582cf1fa3fb868d72709",
    (
        "api/crates/cma/src/config/staging_sandbox.rs",
        "sandbox_from_lookup",
        "28b7afd9f02485f08e318e253d11884c6886de06e0b0a31ff9e9ae2e834e375b",
    ): "d69d1ac0a0f2ba7e118ad44a40d716350805c45c30b1d408aa165e3a221b02fc",
    (
        "api/crates/cma/src/config_validation.rs",
        "required",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "8ce1b33ec375fa766dc3034f53a4d93dbbcb2b8818440b00f304af789d97cc4c",
    (
        "api/crates/cma/src/config_validation.rs",
        "strict_env",
        "b170099c7ee7e198e3076c95ada2a6943ff2144b1b3c90a1bbf24aae3625b815",
    ): "1974e25d3325bb559f29477917ff512fb286b39e2bbcae5284fe1366d4a4a80e",
    (
        "api/crates/cma/src/config_validation.rs",
        "value_or",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "a1e9affc6aef4d214d1c3e9a5a35ba798b7ca8d402016d77c86f6bb97cec42ca",
    (
        "api/crates/cma/src/producer_token.rs",
        "token",
        "a2f703219ec934cfb245aadd7d588d3c6374a7ff061c32f11fb41774f48c2c2f",
    ): "cce8183b77675dadc1631d4da05e3f7883c78dbe6f772486601d07132502d586",
    (
        "api/crates/cma/src/retirement_archive/command.rs",
        "command",
        "bd9471ce5d40904f08ee5c8eb15e28ff8ba8a8612bb9824dc336ac1571cb713c",
    ): "f1c8f2266063b19279a19868bbd1d6077a8988a35be81ad3f293a54cf0340b02",
    (
        "api/crates/cma/src/sandbox/funding/nyxid.rs",
        "new",
        "b170099c7ee7e198e3076c95ada2a6943ff2144b1b3c90a1bbf24aae3625b815",
    ): "35501bbde8a32fe18b4913485ce81e27d62c35c3b66519b55156e9343ed58a08",
    (
        "api/crates/cma/src/sandbox_usage_export/nyxid.rs",
        "new",
        "b170099c7ee7e198e3076c95ada2a6943ff2144b1b3c90a1bbf24aae3625b815",
    ): "407620b22c260b2693ba0f9660f7764f0591450979d4ab1c575b630efd4a9b5c",
    (
        "api/crates/cma/src/store/online_backfill/cli.rs",
        "cohort",
        "bd9471ce5d40904f08ee5c8eb15e28ff8ba8a8612bb9824dc336ac1571cb713c",
    ): "4d0f1565705dd56d7d8f9a8f234e1d056616ccd15d8ef4894dc68af8925398d5",
    (
        "api/crates/cma/src/store/sandbox_usage_export/measured/cli.rs",
        "command",
        "b170099c7ee7e198e3076c95ada2a6943ff2144b1b3c90a1bbf24aae3625b815",
    ): "06583f3d1c46b1f5795e8afda4d4e9dcc33347c9355f3055c94e9bfcb1bb1cba",
    (
        "api/crates/cmaeg/src/config/console.rs",
        "from_lookup",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "1533fcbd12db51e03850e4da57f40415ae54544106a1732acc905dc24c1122ce",
    (
        "api/crates/cmaeg/src/config/graduated.rs",
        "resolve",
        "fe1a35e4cab6cc04b4604b3a87c68388cbf79203978c92bf1ad053fd24c84a2c",
    ): "c61a4ed56b8b90855464a1ac9d1379750e88a337bd1bd2e34438f2e0a5c4b486",
    (
        "api/crates/cmaeg/src/config/media/budgets.rs",
        "budgets",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "36aec8b9cdfbc05ff642ec760ec647c2bbba406380e412f26df089767fe5af70",
    (
        "api/crates/cmaeg/src/config/owner_keys.rs",
        "parse",
        "ba333b5dadfaa20903913c247f3d122331650e1ef1bdd85cca32794416907185",
    ): "49b57f616172007453bcd66f49b5a37834a63491f15056505f9c9c70b605493b",
    (
        "api/crates/cmaeg/src/config/owner_keys.rs",
        "parse",
        "f278b6891fa2d6322f8d98bd37248688fdc37aa0d2473633005b97c3bdd378d3",
    ): "49b57f616172007453bcd66f49b5a37834a63491f15056505f9c9c70b605493b",
    (
        "api/crates/cmaeg/src/config/stt.rs",
        "from_lookup",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "efb7ca388133eca83cc778e94eb7adb324bb58c703ace16c317533edc00a5c1d",
    (
        "api/crates/layer4-runtime/src/config.rs",
        "from_environment",
        "7bf4478a5adee38e984803a16b6102190208d57034cc799ee10c057f889e0afe",
    ): "b84f059c8f3529ec4049fe0e536498c2ff42b378ffe715cf979844d1ac9d8e32",
    (
        "api/crates/layer4-runtime/src/git.rs",
        "checked_with_timeout",
        "7bf4478a5adee38e984803a16b6102190208d57034cc799ee10c057f889e0afe",
    ): "79a2c0d752e5da03b4f5437e7474c39410d661529a8bb78af1c79cb045c1d39e",
    (
        "api/crates/layer4-runtime/src/pool_bootstrap.rs",
        "wait_for_assignment",
        "7bf4478a5adee38e984803a16b6102190208d57034cc799ee10c057f889e0afe",
    ): "ce0d9b4b19515ffa9d2a358b20d7cd4d4e88856e6b3138f948b822a1269747e3",
}

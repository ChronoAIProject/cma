"""Reviewed legacy adapters and the Rust workspace that can consume them.

The workspace digest covers downstream source and file membership. Each
adapter digest also guards its mapped inputs and direct references, with
descriptor families checked separately against source declarations.
"""

# Review source and membership changes with the mapping's input list before
# refreshing this digest with legacy_scope.workspace_digest.
LEGACY_SCOPE_DIGEST = "58bef2a4f163df80dcf80623747857721394db67f7219e8e98a438b44b23a86d"

ADAPTERS = {
    (
        "api/crates/cma-am-auth/src/service_config.rs",
        "from_lookup",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "03ecf5b9041b16af59cbf29b1f1b1815ac478048b79d512b19fb57cde8bd1388",
    (
        "api/crates/cma-effective-config/src/lookup.rs",
        "native",
        "beaa82b2a480cf190744231074f5b1fe588d7f20f9b61f03563ba0d063b1213a",
    ): "32180e6320e306f4f0d3283ea86df3035dbce2f6fca9c278af69da2c5903de3f",
    (
        "api/crates/cma-effective-config/src/lookup.rs",
        "unicode",
        "bd9471ce5d40904f08ee5c8eb15e28ff8ba8a8612bb9824dc336ac1571cb713c",
    ): "5aae050a8043c30d652efd5f841779dd7a34da485438d481f547c8202152830c",
    (
        "api/crates/cma-service-auth/src/mongodb_authority.rs",
        "from_env",
        "b170099c7ee7e198e3076c95ada2a6943ff2144b1b3c90a1bbf24aae3625b815",
    ): "9d00c9d0f9f6deeb8edd36b7b3b9ca6232522a6d6af7e72fe0d829cc0ff8ce59",
    (
        "api/crates/cma/src/config/activity.rs",
        "boolean",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "b627bea9f995062f70d2f6ee3d9b88f205db50d4de7e99d99769d66747c6aae3",
    (
        "api/crates/cma/src/config/creation_outcomes.rs",
        "from_lookup",
        "53b75b4ff1be4194e6aca20711634624c54b08fbdd35b4bf780a14aebbeaa7f5",
    ): "1e18190be26457663567950bbb0454b7d43f7288b585546585c3fc8842a2cfac",
    (
        "api/crates/cma/src/config/creation_outcomes.rs",
        "from_lookup",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "1e18190be26457663567950bbb0454b7d43f7288b585546585c3fc8842a2cfac",
    (
        "api/crates/cma/src/config/creation_outcomes.rs",
        "writer_epoch",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "04ef9c7472e941a4815339714753a91612f4513b923c2888d7345c6be39a9daa",
    (
        "api/crates/cma/src/config/feature_switches.rs",
        "env_names",
        "6a8b3d93b10539ca08d450f4ff25d881fd524d0447c309c575e953d6ebe15697",
    ): "c8166841a4e555b9de754a9eef5302e6506fbde8605681e645c15759af7e91e9",
    (
        "api/crates/cma/src/config/feature_switches.rs",
        "with_bundle",
        "68a498c6f75ab20a270c8befb117dbe49bf4dbec2824b5fc433eb1b5ac18d286",
    ): "1e2f80835a37a4efc42be70e958b4eb864c4e863c6f6f0ecffeb507d063986b8",
    (
        "api/crates/cma/src/config/feature_switches.rs",
        "with_bundle",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "1e2f80835a37a4efc42be70e958b4eb864c4e863c6f6f0ecffeb507d063986b8",
    (
        "api/crates/cma/src/config/features/gates.rs",
        "flag",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "60baf6e16ec19477a429e70316700ac5e34fe6216e34cc091bbc9988c0d7739b",
    (
        "api/crates/cma/src/config/features/home_backup.rs",
        "number",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "a73b30ec0a9e3cb3486cce409b84cdb4c27b71a3f6d386b8284f4ddb0cc914ff",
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
    ): "65ec132e2867681c1254fa351d305ed0c24207c8d973853fca6fbd9b757bcafd",
    (
        "api/crates/cma/src/config/report_views.rs",
        "number",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "904010fab8bfa5a0afd186cb45475998dd4837940f93f3c054ccd2dce42f90b4",
    (
        "api/crates/cma/src/config/repository_runtime_images.rs",
        "with_bundle",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "adeb89289e713ddfff7c3dd1d42370527f319f8c74f709816ea49fb0e73665a1",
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
    ): "03819b6575f54f037d8729f73176aba5e30bbc2b759639f13e0ff590da1c4d54",
    (
        "api/crates/cma/src/config/runtime_capacity.rs",
        "number",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "1515d77667924c0f71861ddce3cf9d69aae06cfc83862891bf743ed87769a709",
    (
        "api/crates/cma/src/config/sandbox_billing.rs",
        "from_lookup",
        "6479293315fcde67b8df4a8fb40a0af61778b1a1a696ddc71ec1c231aa2797e5",
    ): "a3dd18eb2b399ae48e1fad60fcaaf1108dbe9eb4b57df7b99d01190d10e7b05d",
    (
        "api/crates/cma/src/config/sandbox_billing.rs",
        "from_lookup",
        "e864915c3c73f384e6c3f8e1ee3d81d0b07b9bf2d56739edc717380a1cc68599",
    ): "a3dd18eb2b399ae48e1fad60fcaaf1108dbe9eb4b57df7b99d01190d10e7b05d",
    (
        "api/crates/cma/src/config/sandbox_billing.rs",
        "from_lookup",
        "fa34447c5112a4ea8741cddcfcd1bf67987eea684f0da2cc65b61c3b8a22034d",
    ): "a3dd18eb2b399ae48e1fad60fcaaf1108dbe9eb4b57df7b99d01190d10e7b05d",
    (
        "api/crates/cma/src/config/sandbox_metrics.rs",
        "value",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "acfce8d159d9a9bfdf192fcbafc2c5a8539f26e5583f346caa95a59596d74066",
    (
        "api/crates/cma/src/config/staging_sandbox.rs",
        "sandbox_from_lookup",
        "28b7afd9f02485f08e318e253d11884c6886de06e0b0a31ff9e9ae2e834e375b",
    ): "d69d1ac0a0f2ba7e118ad44a40d716350805c45c30b1d408aa165e3a221b02fc",
    (
        "api/crates/cma/src/config_validation.rs",
        "required",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "556bc6d3bdf8582d9e934b92691907248943f3ae752eeb07ba2cd468a415f88b",
    (
        "api/crates/cma/src/config_validation.rs",
        "strict_env",
        "b170099c7ee7e198e3076c95ada2a6943ff2144b1b3c90a1bbf24aae3625b815",
    ): "8bad2995bc8eed46c6fa3f979ddd44b7fb067661bf3e9333bd61343274c023a9",
    (
        "api/crates/cma/src/config_validation.rs",
        "value_or",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "a1e9affc6aef4d214d1c3e9a5a35ba798b7ca8d402016d77c86f6bb97cec42ca",
    (
        "api/crates/cma/src/producer_token.rs",
        "token",
        "a2f703219ec934cfb245aadd7d588d3c6374a7ff061c32f11fb41774f48c2c2f",
    ): "c9522ffe86d32e232f8ccc21246569ec0862add23b76b278eb44820528d2e993",
    (
        "api/crates/cma/src/retirement_archive/command.rs",
        "command",
        "bd9471ce5d40904f08ee5c8eb15e28ff8ba8a8612bb9824dc336ac1571cb713c",
    ): "f1c8f2266063b19279a19868bbd1d6077a8988a35be81ad3f293a54cf0340b02",
    (
        "api/crates/cma/src/sandbox/funding/nyxid.rs",
        "new",
        "b170099c7ee7e198e3076c95ada2a6943ff2144b1b3c90a1bbf24aae3625b815",
    ): "60b332e5a8c4bbbb17ce0408d7e9f7b11d532d0ba9aef50ddc7f1a4ce195117b",
    (
        "api/crates/cma/src/sandbox_usage_export/nyxid.rs",
        "new",
        "b170099c7ee7e198e3076c95ada2a6943ff2144b1b3c90a1bbf24aae3625b815",
    ): "db4bd7bec3b0363020c32bef4c0605c0fb96c92e192cb6e072c6168d1d3d2bf8",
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
    ): "fb972978afe544ffce7db600b38bbd28584b686394089f79e3ed48d92b9eb1c5",
    (
        "api/crates/cmaeg/src/config/graduated.rs",
        "resolve",
        "fe1a35e4cab6cc04b4604b3a87c68388cbf79203978c92bf1ad053fd24c84a2c",
    ): "e1109ba76252c26ecd73a08b41a19a09d785b09caa88a2f4915b5e415e9dfe32",
    (
        "api/crates/cmaeg/src/config/media/budgets.rs",
        "budgets",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "d890c20a826918f4181f085ba0deb9f9db31880dd3adb571b9a300c6aeda791a",
    (
        "api/crates/cmaeg/src/config/owner_keys.rs",
        "parse",
        "ba333b5dadfaa20903913c247f3d122331650e1ef1bdd85cca32794416907185",
    ): "7ab9a628251a4e994019e4c12625f209e52ae3e529e3e3bc744807f30c3d24d3",
    (
        "api/crates/cmaeg/src/config/owner_keys.rs",
        "parse",
        "f278b6891fa2d6322f8d98bd37248688fdc37aa0d2473633005b97c3bdd378d3",
    ): "7ab9a628251a4e994019e4c12625f209e52ae3e529e3e3bc744807f30c3d24d3",
    (
        "api/crates/cmaeg/src/config/stt.rs",
        "from_lookup",
        "b5c984a537a2597ef13f2af1205998b6c8319865ce91b9e40bfb1932a4e95424",
    ): "80350af1795601cdfaf3e8358e3a2fc23025192b0ab500f1eea58b216559ba87",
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

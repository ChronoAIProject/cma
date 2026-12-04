"""Architectural tiers and purity policy for the CMAEG Cargo graph."""

POLICY = {'allow': {'cmaeg': ['cma-allocator-qualification',
                     'cma-effective-config',
                     'cma-resource-execution-protocol',
                     'cma-runtime-policy',
                     'cma-service-auth',
                     'cma-service-migrations',
                     'cmaeg-console',
                     'cmaeg-core',
                     'cmaeg-delivery',
                     'cmaeg-discord',
                     'cmaeg-engine',
                     'cmaeg-execution',
                     'cmaeg-github',
                     'cmaeg-http',
                     'cmaeg-ingress',
                     'cmaeg-lark',
                     'cmaeg-media',
                     'cmaeg-providers',
                     'cmaeg-storage',
                     'cmaeg-telegram',
                     'cmaeg-tools',
                     'cmaeg-whatsapp'],
           'cmaeg-console': ['cmaeg-core'],
           'cmaeg-core': [],
           'cmaeg-delivery': ['cmaeg-core'],
           'cmaeg-discord': ['cmaeg-core'],
           'cmaeg-engine': ['cma-resource-execution-protocol', 'cmaeg-core'],
           'cmaeg-execution': ['cmaeg-core',
                               'cmaeg-delivery',
                               'cmaeg-engine',
                               'cmaeg-media',
                               'cmaeg-providers',
                               'cmaeg-storage'],
           'cmaeg-github': ['cmaeg-core'],
           'cmaeg-http': ['cmaeg-console',
                          'cmaeg-core',
                          'cmaeg-delivery',
                          'cmaeg-discord',
                          'cmaeg-engine',
                          'cmaeg-execution',
                          'cmaeg-github',
                          'cmaeg-ingress',
                          'cmaeg-lark',
                          'cmaeg-media',
                          'cmaeg-providers',
                          'cmaeg-storage',
                          'cmaeg-telegram',
                          'cmaeg-tools',
                          'cmaeg-whatsapp'],
           'cmaeg-ingress': ['cmaeg-core',
                             'cmaeg-delivery',
                             'cmaeg-discord',
                             'cmaeg-engine',
                             'cmaeg-execution',
                             'cmaeg-github',
                             'cmaeg-lark',
                             'cmaeg-storage',
                             'cmaeg-telegram',
                             'cmaeg-whatsapp'],
           'cmaeg-lark': ['cmaeg-core'],
           'cmaeg-media': ['cmaeg-core'],
           'cmaeg-providers': ['cmaeg-core', 'cmaeg-engine', 'cmaeg-storage'],
           'cmaeg-storage': ['cma-resource-execution-protocol',
                             'cma-service-migrations',
                             'cmaeg-core'],
           'cmaeg-telegram': ['cmaeg-core'],
           'cmaeg-tools': ['cmaeg-core'],
           'cmaeg-whatsapp': ['cmaeg-core']},
 'core_engine_activation': 'default closure must be schema-free (unrelated '
                           'default features are permitted); every '
                           'schema-reaching root feature combination must '
                           'imply openapi; direct schema declarations must be '
                           'optional normal dependencies enabled by openapi',
 'dependency_sections': ['dependencies',
                         'build-dependencies',
                         'dev-dependencies',
                         'build_dependencies',
                         'dev_dependencies'],
 'external_activation': 'all locked edges are potential; '
                        'default-features=false never removes opaque lock '
                        'edges',
 'feature_unification': 'additive per audit root across normal/build/dev and '
                        'target declarations; no unrelated workspace-root '
                        'feature unification',
 'gated_schema_crates': ['cmaeg-core', 'cmaeg-engine'],
 'identity': 'canonical package name plus exact version and source; workspace '
             'inheritance uses canonical aliases; feature references remain exact strings',
 'legacy_schema_prefixes': {'cmaeg-core': ['utoipa', 'meteroid-utoipa-']},
 'schema_transition': 'featureless core/engine retain the reviewed declared schema '
                      'policy; feature declarations or optional schema dependencies '
                      'activate the openapi gate checks; leaves are always strict',
 'leaf_activation': 'all named root features plus every root optional '
                    'declaration; local transitive features follow requests',
 'leaf_crates': ['cmaeg-console',
                 'cmaeg-delivery',
                 'cmaeg-discord',
                 'cmaeg-github',
                 'cmaeg-lark',
                 'cmaeg-media',
                 'cmaeg-storage',
                 'cmaeg-telegram',
                 'cmaeg-tools',
                 'cmaeg-whatsapp'],
 'leaf_forbidden_exceptions': {'cmaeg-storage': ['mongodb']},
 'leaf_forbidden_exact': ['axum',
                          'cma-service-auth',
                          'hyper',
                          'mongodb',
                          'reqwest',
                          'tokio-tungstenite',
                          'tower-http'],
 'leaf_presence': 'check present leaves; --require-all-leaves fails if any of '
                  'the registered leaves are absent',
 'schema_gate': 'openapi',
 'schema_prefixes': ['utoipa', 'meteroid-utoipa'],
 'self_dev_exception': 'only literal top-level dev-dependencies with path="." '
                       'resolving to same manifest; omit tier/cycle edge only; '
                       'keep feature activation and purity checks',
 'source_validation': 'local declarations require matching member paths; '
                      'reject external identities sharing a member name; '
                      'registry declarations cannot bind git/local identities; '
                      'git URLs and branch/tag/rev selectors must match; named '
                      'registries and patch/replace need unavailable '
                      'configuration and fail closed',
 'targets': 'union of every target table; never evaluate host cfg',
 'unconditional_forbidden': {'cmaeg-core': ['axum', 'mongodb', 'reqwest'],
                             'cmaeg-engine': ['axum',
                                              'mongodb',
                                              'reqwest',
                                              'seccompiler',
                                              'tokio-tungstenite'],
                             'cmaeg-execution': ['axum'],
                             'cmaeg-github': ['axum'],
                             'cmaeg-storage': ['axum', 'reqwest']}}
ALLOW = {name: frozenset(deps) for name, deps in POLICY["allow"].items()}
LEAVES = frozenset(POLICY["leaf_crates"])
SCHEMA_PREFIXES = tuple(POLICY["schema_prefixes"])
GATED = frozenset(POLICY["gated_schema_crates"])
SECTIONS = tuple(POLICY["dependency_sections"])


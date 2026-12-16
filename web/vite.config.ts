import { configDefaults, defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';
import { buildIdentity, buildIdentityEvidence } from './build/identity';
import {
  inputRefusalRecoveryEnabled,
  replicaRecoveryEnabled,
  recoveryEvidence,
} from './build/recovery';
import { webBuildEvidence } from './build/webBuildEvidence';
import { systemText } from './build/systemText';
import { componentCatalogue } from './build/componentCatalogue';
import { compressLargeChunks } from './build/compressLargeChunks';
import { devFixtures } from './build/devFixtures';
import { htmlPreview } from './build/htmlPreview';
import { fileURLToPath } from 'node:url';

export default defineConfig(({ command, mode }) => {
  const identity = buildIdentity(process.env);
  const recovery = replicaRecoveryEnabled(process.env);
  const inputRefusal = inputRefusalRecoveryEnabled(process.env);
  let htmlEntry: string | undefined;
  const applicationChunks = new Set<string>();
  return {
    // `npm run dev:fixtures` only: answers /auth and /api locally (build/devFixtures.ts).
    plugins: [
      react(),
      htmlPreview(),
      componentCatalogue(),
      compressLargeChunks(),
      buildIdentityEvidence(identity),
      recoveryEvidence(identity, recovery, inputRefusal),
      webBuildEvidence(identity, {
        CHRONO_WEB_REPLICA_RECOVERY_ENABLED: process.env.CHRONO_WEB_REPLICA_RECOVERY_ENABLED,
        CHRONO_WEB_INPUT_REFUSAL_RECOVERY_ENABLED:
          process.env.CHRONO_WEB_INPUT_REFUSAL_RECOVERY_ENABLED,
      }),
      ...(command === 'serve' && mode === 'fixtures' ? [devFixtures()] : []),
    ],
    build: {
      minify: 'esbuild',
      modulePreload: {
        resolveDependencies(filename, dependencies, { hostType, hostId }) {
          if (hostType === 'html' && hostId === 'index.html') {
            htmlEntry = filename;
          }
          // A route imported by the application also depends on the running
          // entry. Preloading it a second time can fail in Firefox.
          if (hostType === 'js' && hostId === htmlEntry) applicationChunks.add(filename);
          if (
            hostType === 'js' &&
            htmlEntry !== undefined &&
            (hostId === htmlEntry ||
              applicationChunks.has(hostId) ||
              /^assets\/usageChartLibrary-[A-Za-z0-9_-]+\.js$/.test(filename))
          ) {
            return dependencies.filter((dependency) => dependency !== htmlEntry);
          }
          return dependencies;
        },
      },
      rollupOptions: {
        output: {
          // Let Rollup combine small chunks with compatible importers to keep
          // the route split from inflating the total compressed output.
          experimentalMinChunkSize: 15_000,
        },
      },
    },
    css: { postcss: { plugins: [systemText()] } },
    server: {
      fs: {
        // Public gateway assets are owned by the backend component.
        allow: ['.', '../api/crates/cmaeg/assets/docs'].map((path) =>
          fileURLToPath(new URL(path, import.meta.url)),
        ),
      },
    },
    resolve: {
      alias: {
        '@cma/client': fileURLToPath(new URL('./src/api-client/index.ts', import.meta.url)),
      },
    },
    // Bundle constants and artifact evidence share one validated identity.
    define: {
      __CHRONO_BUILD__: JSON.stringify(identity.version),
      __CHRONO_BUILD_SHA__: JSON.stringify(identity.revision),
      __CHRONO_BUILD_LOCAL__: JSON.stringify(identity.local),
      __CHRONO_WEB_REPLICA_RECOVERY_ENABLED__: JSON.stringify(recovery),
      __CHRONO_WEB_INPUT_REFUSAL_RECOVERY_ENABLED__: JSON.stringify(inputRefusal),
    },
    test: {
      include:
        mode === 'approval-contract'
          ? ['src/api-client/tests/external-approval-wire.contract.ts']
          : configDefaults.include,
      // Web CI runs these suites directly with node:test.
      exclude: [
        ...configDefaults.exclude,
        'e2e/owner-timing/run.test.mjs',
        'scripts/ci-browser-inventory.test.mjs',
        'scripts/ci-native-replay-bridge.test.mjs',
        'scripts/ci-pinned-browser.test.mjs',
        'scripts/migration-counts.test.mjs',
        'scripts/css-boundaries.test.mjs',
        'scripts/css-collisions.test.mjs',
      ],
      globals: true,
      // Components under test render real DOM and use browser focus behavior.
      environment: 'jsdom',
      setupFiles: ['./src/test/setup.ts'],
      coverage: {
        provider: 'v8',
        // Vitest applies these thresholds when coverage is enabled.
        // The critical coverage run in scripts/ci-unit.mjs selects its own source files.
        thresholds: { lines: 80, functions: 80, branches: 80, statements: 80 },
        include: ['src/**/*.{ts,tsx}'],
        exclude: ['src/**/*.test.{ts,tsx}', 'src/test/**', 'src/main.tsx'],
      },
    },
  };
});

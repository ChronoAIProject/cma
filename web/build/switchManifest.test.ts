// @vitest-environment node

import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { runInNewContext } from 'node:vm';
import { build } from 'vite';
import { afterEach, expect, it, vi } from 'vitest';
import { readWebSwitchCatalog } from './switchManifest';
import type { WebSwitchManifest } from '../src/shell/switchManifest';

const catalog = readWebSwitchCatalog();
const revision = '0123456789abcdef'.repeat(2) + '01234567';

afterEach(() => vi.unstubAllEnvs());

it.each([
  { processInput: undefined, fileInput: undefined, source: 'default', input: null },
  { processInput: 'false', fileInput: 'true', source: 'process', input: false },
  { processInput: 'true', fileInput: 'false', source: 'process', input: true },
  { processInput: undefined, fileInput: 'true', source: 'env-file', input: true },
  {
    processInput: 'fixture-invalid-text',
    fileInput: undefined,
    source: 'process',
    input: 'invalid',
  },
])('binds manifest and bundle with $source input $input', async (sample) => {
  const envDir = mkdtempSync(join(tmpdir(), 'cma-switch-manifest-'));
  try {
    vi.stubEnv('CHRONO_BUILD_ARTIFACT', 'promotable');
    vi.stubEnv('CHRONO_BUILD', `git-${revision.slice(0, 12)}`);
    vi.stubEnv('CHRONO_BUILD_SHA', revision);
    vi.stubEnv('VITE_UNREGISTERED_FIXTURE', 'fixture-unregistered-text');
    for (const entry of catalog.entries) vi.stubEnv(entry.key, sample.processInput);
    if (sample.fileInput !== undefined) {
      writeFileSync(
        join(envDir, '.env.production'),
        catalog.entries.map(({ key }) => `${key}=${sample.fileInput}\n`).join(''),
      );
    }
    const result = await build({
      configFile: new URL('../vite.config.ts', import.meta.url).pathname,
      mode: 'production',
      envDir,
      logLevel: 'silent',
      plugins: [
        {
          name: 'switch-manifest-parity',
          resolveId: (id) => (id === 'virtual:manifest-parity' ? id : null),
          load(id) {
            if (id !== 'virtual:manifest-parity') return null;
            const consumers = catalog.entries.map(({ key }) => `import.meta.env.${key} === 'true'`);
            return `import { manifest } from 'virtual:web-switch-manifest';
            globalThis.parity = { manifest, effective: [${consumers.join(',')}] };`;
          },
        },
      ],
      build: { write: false, minify: false, rollupOptions: { input: 'virtual:manifest-parity' } },
    });
    if ('on' in result || Array.isArray(result)) throw new Error('Expected one build output');
    const evidence = result.output.find(
      (file) => file.type === 'asset' && file.fileName === 'switch-manifest.json',
    );
    const chunk = result.output.find((file) => file.type === 'chunk');
    if (!evidence || !chunk || typeof evidence.source !== 'string')
      throw new Error('Missing compiled manifest');
    expect(evidence.source).not.toMatch(
      /fixture-(?:invalid|unregistered)-text|VITE_UNREGISTERED_FIXTURE/,
    );
    expect(chunk.code).not.toMatch(
      /fixture-(?:invalid|unregistered)-text|VITE_UNREGISTERED_FIXTURE/,
    );
    const manifest: WebSwitchManifest = JSON.parse(evidence.source);
    const sandbox: { parity?: { manifest: WebSwitchManifest; effective: boolean[] } } = {};
    runInNewContext(chunk.code, sandbox);
    expect(sandbox.parity?.manifest).toEqual(manifest);
    expect(sandbox.parity?.effective).toEqual(manifest.switches.map(({ effective }) => effective));
    expect(manifest.registryVersion).toBe(catalog.version);
    expect(manifest.build).toMatchObject({ revision, local: false });
    expect(manifest.promotionScope).toBe('unverified');
    expect(manifest.switches).toEqual(
      catalog.entries.map((entry) => ({
        ...entry,
        source: sample.source,
        input: sample.input,
        effective: sample.input === true,
      })),
    );
    const { digest, ...facts } = manifest;
    expect(digest).toBe(createHash('sha256').update(JSON.stringify(facts)).digest('hex'));
  } finally {
    rmSync(envDir, { recursive: true, force: true });
  }
});

it('passes every registered browser switch through the image build boundary', () => {
  const dockerfile = readFileSync(new URL('../Dockerfile', import.meta.url), 'utf8');
  const boundary = dockerfile.split('RUN npm run build')[0] ?? '';
  for (const entry of catalog.entries) {
    expect(boundary).toContain(`ARG ${entry.key}=${entry.default}\n`);
    expect(boundary).toContain(`${entry.key}=$${entry.key}`);
  }
  expect(dockerfile).toContain('mv dist/switch-manifest.json /build/image/switch-manifest.json');
});

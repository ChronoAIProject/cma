// @vitest-environment node
import { build, type Plugin } from 'vite';
import { minify } from 'terser';
import { expect, it, vi } from 'vitest';
import { compressLargeChunks } from './compressLargeChunks';

vi.mock('terser', { spy: true });

const entrySources: Record<string, string> = {
  rfb: `export const fixture = '${'a'.repeat(110_000)}';`,
  RichDocumentEditor: `export const fixture = '${'b'.repeat(110_000)}';`,
  large: `export const fixture = '${'c'.repeat(110_000)}';`,
  small: `export const fixture = 'value';`,
};

async function renderChunks(plugins: Plugin[]) {
  const result = await build({
    configFile: false,
    logLevel: 'silent',
    plugins: [
      {
        name: 'compression-fixture',
        resolveId(id) {
          return id in entrySources ? id : null;
        },
        load(id) {
          return entrySources[id] ?? null;
        },
      },
      ...plugins,
    ],
    build: {
      minify: 'esbuild',
      write: false,
      rollupOptions: { input: Object.keys(entrySources), preserveEntrySignatures: 'strict' },
    },
  });
  if (Array.isArray(result) || !('output' in result))
    throw new Error('Expected a single build output');
  return new Map(
    result.output.flatMap((chunk) => (chunk.type === 'chunk' ? [[chunk.name, chunk.code]] : [])),
  );
}

it('preserves reviewed and small assets while compressing larger chunks', async () => {
  const baseline = await renderChunks([]);
  const compressed = await renderChunks([compressLargeChunks()]);
  for (const name of ['rfb', 'RichDocumentEditor', 'small']) {
    expect(compressed.get(name)).toBeDefined();
    expect(compressed.get(name)).toEqual(baseline.get(name));
  }
  expect(minify).toHaveBeenCalledExactlyOnceWith(baseline.get('large'), {
    module: true,
    safari10: true,
    sourceMap: false,
  });
});

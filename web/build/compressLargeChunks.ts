import type { Plugin } from 'vite';

const minimumChunkLength = 100_000;
// These assets have image policy evidence tied to their esbuild output.
const esbuildOnly = new Set(['rfb', 'RichDocumentEditor']);

export function compressLargeChunks(): Plugin {
  return {
    name: 'compress-large-chunks',
    apply: 'build',
    renderChunk: {
      order: 'post',
      async handler(code, chunk, output) {
        if (code.length < minimumChunkLength || esbuildOnly.has(chunk.name)) return null;

        const { minify } = await import('terser');
        const result = await minify(code, {
          module: output.format === 'es',
          safari10: true,
          sourceMap: Boolean(output.sourcemap),
        });
        if (result.code === undefined) this.error(`Terser returned no code for ${chunk.name}`);
        return { code: result.code, map: typeof result.map === 'string' ? result.map : null };
      },
    },
  };
}

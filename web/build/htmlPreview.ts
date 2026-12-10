import { createHash } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { build, type Plugin } from 'vite';
import type { Connect } from 'vite';

const filename = 'html-preview-renderer.html';
const headers = {
  'Content-Type': 'text/html; charset=utf-8',
  'Content-Security-Policy':
    "sandbox allow-scripts; frame-ancestors 'self'; base-uri 'none'; form-action 'none'",
  'Referrer-Policy': 'no-referrer',
  'X-Content-Type-Options': 'nosniff',
  'Cache-Control': 'no-store',
};

async function rendererDocument() {
  const bundle = await build({
    configFile: false,
    publicDir: false,
    logLevel: 'error',
    build: {
      write: false,
      minify: 'esbuild',
      lib: {
        entry: fileURLToPath(new URL('../src/preview/htmlPreviewRuntime.ts', import.meta.url)),
        name: 'CmaHtmlPreview',
        formats: ['iife'],
      },
    },
  });
  const output = Array.isArray(bundle) ? bundle[0] : bundle;
  const chunk = output && 'output' in output ? output.output[0] : undefined;
  if (!chunk || chunk.type !== 'chunk') throw new Error('Expected an HTML preview renderer chunk');
  const script = chunk.code.replace(/<\/script/gi, '<\\/script');
  const digest = createHash('sha256').update(script).digest('base64');
  const policy = `default-src 'none'; script-src 'sha256-${digest}'; script-src-attr 'none'; style-src 'none'; img-src data:; connect-src 'none'; font-src 'none'; media-src 'none'; object-src 'none'; frame-src 'none'; worker-src 'none'; base-uri 'none'; form-action 'none'`;
  return `<!doctype html><html><head><meta http-equiv="Content-Security-Policy" content="${policy}"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Static HTML preview</title></head><body><script>${script}</script></body></html>`;
}

export function htmlPreview(): Plugin {
  let shell: Promise<string> | undefined;
  const serve: Connect.NextHandleFunction = (request, response, next) => {
    if (request.url !== `/${filename}`) return next();
    void (shell ??= rendererDocument()).then((html) => {
      response.writeHead(200, headers).end(html);
    }, next);
  };
  return {
    name: 'cma-html-preview',
    configureServer(server) {
      server.middlewares.use(serve);
    },
    configurePreviewServer(server) {
      server.middlewares.use(`/${filename}`, (_request, response, next) => {
        for (const [key, value] of Object.entries(headers)) response.setHeader(key, value);
        next();
      });
    },
    async generateBundle() {
      this.emitFile({ type: 'asset', fileName: filename, source: await rendererDocument() });
    },
  };
}

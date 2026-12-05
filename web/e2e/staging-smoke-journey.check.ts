import { execFile } from 'node:child_process';
import { mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';

const cli = createRequire(import.meta.url).resolve('@playwright/test/cli');
const web = fileURLToPath(new URL('../', import.meta.url));
test.setTimeout(90_000);
const detailPath = '/agents/agt_fixture';
const listPage = '<main><h1>Agents</h1>';
const listedAgent =
  '<ul aria-label="Agents in this scope"><li><a href="/agents/agt_fixture">Fixture</a></li></ul>';
const pages = new Map([
  [detailPath, '<button>Show Agent details</button>'],
  [
    '/operations',
    '<section aria-label="Sandbox resource dashboard"><div data-usage-state="committed">Ready</div></section>',
  ],
  [
    '/usage',
    '<div role="dialog" aria-label="Your usage"><div data-usage-state="committed">Ready</div></div>',
  ],
  ['/event-gateway', '<p>No channels yet.</p>'],
  [
    '/artifacts',
    '<section aria-label="Artifacts"><div class="document-gallery" aria-busy="false">A place for your next idea</div></section>',
  ],
]);

type Scenario = 'expired' | 'redirect' | 'unavailable' | 'blocked list' | 'empty list' | 'healthy';

async function smoke(scenario: Scenario) {
  const output = await mkdtemp(join(tmpdir(), 'cma-smoke-journey-check-'));
  const storage = join(output, 'state.json');
  const requests: string[] = [];
  const server = createServer((request, response) => {
    if (request.url === '/favicon.ico') {
      response.writeHead(204).end();
      return;
    }
    requests.push(`${request.method} ${request.url}`);
    if (request.url === '/auth/session') {
      if (scenario === 'redirect') {
        response.writeHead(302, { Location: '/auth/login' }).end();
        return;
      }
      const status = scenario === 'expired' ? 401 : scenario === 'unavailable' ? 503 : 200;
      response.writeHead(status, { 'Content-Type': 'application/json' });
      response.end(JSON.stringify({ authenticated: status === 200 }));
      return;
    }
    if (request.url === '/agents') {
      if (scenario === 'blocked list') {
        response.writeHead(503).end();
        return;
      }
      const content =
        scenario === 'empty list'
          ? '<p>No Agents match this scope and these filters.</p>'
          : listedAgent;
      response.writeHead(200, { 'Content-Type': 'text/html' }).end(listPage + content + '</main>');
      return;
    }
    const page = pages.get(request.url ?? '');
    if (page) response.writeHead(200, { 'Content-Type': 'text/html' }).end(page);
    else response.writeHead(404).end();
  });
  try {
    await writeFile(storage, JSON.stringify({ cookies: [], origins: [] }), { mode: 0o600 });
    await new Promise<void>((resolve, reject) => {
      server.once('error', reject);
      server.listen(0, '127.0.0.1', resolve);
    });
    const address = server.address();
    if (!address || typeof address === 'string') throw new Error('Smoke fixture port missing');
    const run = await new Promise<{ code: number; stdout: string; stderr: string }>(
      (resolve, reject) => {
        execFile(
          process.execPath,
          [cli, 'test', '--config', 'e2e/staging-smoke.config.ts'],
          {
            cwd: web,
            env: {
              ...process.env,
              CMA_STAGING_SMOKE_URL: `http://127.0.0.1:${address.port}`,
              CMA_STAGING_SMOKE_STORAGE_STATE: storage,
              CMA_STAGING_SMOKE_OUTPUT_PARENT: output,
            },
            timeout: 60_000,
          },
          (error, stdout, stderr) => {
            if (!error) resolve({ code: 0, stdout, stderr });
            else if (typeof error.code === 'number') resolve({ code: error.code, stdout, stderr });
            else reject(error);
          },
        );
      },
    );
    const dirs = await readdir(output, { withFileTypes: true });
    let summary: string | undefined;
    let screenshots: string[] = [];
    for (const entry of dirs.filter((entry) => entry.isDirectory())) {
      const directory = join(output, entry.name);
      const files = await readdir(directory);
      if (!files.includes('summary.md')) continue;
      summary = await readFile(join(directory, 'summary.md'), 'utf8');
      screenshots = files.filter((file) => file.endsWith('.png'));
    }
    if (summary === undefined) {
      throw new Error(`Smoke summary missing (exit ${run.code}): ${run.stdout}
${run.stderr}`);
    }
    return { ...run, requests, summary, screenshots };
  } finally {
    server.closeAllConnections();
    if (server.listening) await new Promise<void>((resolve) => server.close(() => resolve()));
    await rm(output, { recursive: true, force: true });
  }
}

for (const [scenario, message] of [
  ['expired', 'Session expired. Sign in and supply a fresh storage state.'],
  ['redirect', 'Session check failed (HTTP 302).'],
  ['unavailable', 'Session check failed (HTTP 503).'],
] as const) {
  test(`LOCAL smoke reports only the ${scenario} session precondition`, async () => {
    const run = await smoke(scenario);
    expect(run.code).toBe(1);
    expect(run.requests).toEqual(['GET /auth/session']);
    expect(run.screenshots).toEqual([]);
    expect(run.summary.trim().split('\n').slice(2)).toEqual([`| Session | FAIL | ${message} |`]);
    expect(run.stdout.split(message)).toHaveLength(2);
  });
}

test('LOCAL smoke reports Agent detail blocked when the Agents list fails', async () => {
  const run = await smoke('blocked list');
  expect(run.code).toBe(1);
  expect(run.summary).toContain('| Agents list | FAIL |');
  expect(run.summary).toContain('| Agent detail | BLOCKED | Agents list did not pass. |');
  expect(run.requests).not.toContain(`GET ${detailPath}`);
  expect(run.screenshots).toHaveLength(4);
});

test('LOCAL smoke reports the missing Agent only after a successful empty list', async () => {
  const run = await smoke('empty list');
  expect(run.code).toBe(1);
  expect(run.summary).toContain('| Agents list | PASS |');
  expect(run.summary).toContain(
    '| Agent detail | FAIL | An existing Agent in the list is required |',
  );
  expect(run.requests).not.toContain(`GET ${detailPath}`);
});

test('LOCAL signed-in smoke keeps six results and six screenshots', async () => {
  const run = await smoke('healthy');
  expect(run.code).toBe(0);
  expect(run.requests[0]).toBe('GET /auth/session');
  expect(run.requests).toContain(`GET ${detailPath}`);
  expect(run.summary.match(/\| PASS \|/g)).toHaveLength(6);
  expect(run.screenshots).toHaveLength(6);
});

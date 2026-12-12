import { createServer, get } from 'node:http';
import { readFileSync } from 'node:fs';
import { expect, test, type Page, type Request } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

const noticeKey = 'cma.auth.sign-out';
const signedIn = {
  authenticated: true,
  subject: 'local-owner',
  display_name: 'Local owner',
  capabilities: ['use_own_sandboxes', 'create_sandbox'],
};

const confirmationScript = readFileSync(
  new URL('../../api/crates/cma-am-auth/src/auth/logout_confirmation.js', import.meta.url),
  'utf8',
);

async function logoutServer(
  preview: string,
  logoutStatus: number,
  landingStatus: number,
  mixed = false,
) {
  const upstream = new URL(preview);
  if (
    upstream.protocol !== 'http:' ||
    !['127.0.0.1', 'localhost'].includes(upstream.hostname) ||
    !upstream.port ||
    upstream.username ||
    upstream.password ||
    upstream.pathname !== '/' ||
    upstream.search ||
    upstream.hash
  )
    throw new Error('Logout fixture requires a configured loopback preview origin.');
  let signedOut = false;
  let oldPostPending = logoutStatus === 405;
  const requests: { path: string; status: number; document?: string }[] = [];
  const server = createServer((request, response) => {
    const target = request.url;
    if (!target?.startsWith('/') || target.startsWith('//') || target.includes('\\')) {
      response.writeHead(400).end();
      return;
    }
    const url = new URL(target, upstream);
    if (url.origin !== upstream.origin || url.pathname !== target.split('?')[0] || url.hash) {
      response.writeHead(400).end();
      return;
    }
    if (url.pathname === '/auth/logout') {
      if (request.method === 'POST' && oldPostPending) {
        requests.push({ path: '/auth/logout', status: 405 });
        if (mixed) oldPostPending = false;
        response.writeHead(405, { Allow: 'GET, HEAD' }).end();
        return;
      }
      if (request.method === 'GET') {
        if (oldPostPending) {
          signedOut = true;
          requests.push({ path: '/auth/logout', status: 303 });
          response.writeHead(303, { Location: '/' }).end();
          return;
        }
        requests.push({ path: '/auth/logout', status: 200 });
        response
          .writeHead(200, {
            'Content-Type': 'text/html',
            'Content-Security-Policy':
              "default-src 'none'; script-src 'nonce-fixture'; connect-src 'self'",
            'Referrer-Policy': ['same-origin', 'strict-origin-when-cross-origin'],
          })
          .end(
            `<button id="sign-out">Sign out</button><p id="status"></p><script nonce="fixture">${confirmationScript}</script>`,
          );
        return;
      }
      if (
        request.method !== 'POST' ||
        request.headers['x-cma-logout'] !== '1' ||
        request.headers.origin !== `http://${request.headers.host}` ||
        request.headers['sec-fetch-site'] !== 'same-origin'
      ) {
        response.writeHead(403).end();
        return;
      }
      const status = mixed ? 303 : logoutStatus;
      signedOut = status === 303;
      requests.push({ path: '/auth/logout', status });
      if (signedOut) response.setHeader('Location', '/');
      response.writeHead(status).end();
    } else if (url.pathname === '/auth/session') {
      const status = signedOut ? 401 : 200;
      requests.push({ path: '/auth/session', status });
      response
        .writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' })
        .end(
          JSON.stringify(signedOut ? { authenticated: false, silent_sign_in: false } : signedIn),
        );
    } else if (url.pathname === '/' && signedOut && landingStatus === 503) {
      requests.push({ path: '/', status: 503, document: request.headers['sec-fetch-dest'] });
      response.writeHead(503).end('Synthetic landing unavailable');
    } else {
      const fail = () => {
        if (!response.headersSent) response.writeHead(502).end();
        else response.destroy();
      };
      const forward = get(
        {
          hostname: upstream.hostname,
          port: upstream.port,
          path: url.pathname + url.search,
        },
        (asset) => {
          const status = asset.statusCode ?? 502;
          if (status >= 300 && status < 400) {
            asset.resume();
            fail();
            return;
          }
          requests.push({
            path: url.pathname,
            status,
            document: request.headers['sec-fetch-dest'],
          });
          response.writeHead(status, {
            'Content-Type': asset.headers['content-type'] ?? 'application/octet-stream',
          });
          asset.on('error', fail);
          asset.pipe(response);
        },
      );
      forward.on('error', fail);
      forward.setTimeout(8000, () => forward.destroy());
      response.on('close', () => forward.destroy());
    }
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  if (!address || typeof address === 'string') throw new Error('Missing local logout fixture port');
  return {
    origin: `http://127.0.0.1:${address.port}`,
    signOutSequence: () =>
      requests
        .slice(requests.findIndex(({ path }) => path === '/auth/logout'))
        .filter(({ path }) => ['/', '/auth/logout', '/auth/session'].includes(path)),
    close: () =>
      new Promise<void>((resolve) => {
        server.close(() => resolve());
        server.closeAllConnections();
      }),
  };
}

test('LOCAL logout fixture restricts preview forwarding to the configured origin', async ({
  baseURL,
}) => {
  const fixture = await logoutServer(baseURL!, 303, 200);
  try {
    const expected = await fetch(new URL('/build-info.json', baseURL));
    const forwarded = await fetch(new URL('/build-info.json', fixture.origin));
    expect(forwarded.status).toBe(200);
    expect(await forwarded.text()).toBe(await expected.text());

    // Only canonical, origin-relative HTTP request targets are accepted.
    for (const path of ['http://example.invalid/build-info.json', '/assets/../build-info.json']) {
      const status = await new Promise<number | undefined>((resolve, reject) => {
        get({ hostname: '127.0.0.1', port: new URL(fixture.origin).port, path }, (response) => {
          response.resume();
          resolve(response.statusCode);
        }).on('error', reject);
      });
      expect(status).toBe(400);
    }
  } finally {
    await fixture.close();
  }
});

async function prepare(page: Page, origin: string) {
  const boundary = new LocalStartup();
  await boundary.route(page, origin);
  await page.route(`${origin}/auth/session`, (route) => route.continue());
  return boundary;
}

const composer = (page: Page) => page.getByRole('textbox', { name: 'Message', exact: true });
async function signOut(page: Page) {
  await page.getByRole('button', { name: /Account menu for/ }).click();
  await page.getByRole('menuitem', { name: 'Sign out', exact: true }).click();
}

for (const [name, logoutStatus, landingStatus] of [
  ['ordinary logout', 303, 200],
  ['landing unavailable', 303, 503],
  ['revocation unavailable', 503, 200],
  ['older server', 405, 200],
] as const) {
  test(`LOCAL sign-out HTTP boundary: ${name}`, async ({ page, context, baseURL }) => {
    const server = await logoutServer(baseURL!, logoutStatus, landingStatus);
    const sibling = await context.newPage();
    try {
      await Promise.all([page, sibling].map((tab) => prepare(tab, server.origin)));
      for (const tab of [page, sibling]) await tab.goto(`${server.origin}/agents/agt_contract`);
      await composer(sibling).fill('Synthetic private draft');
      await signOut(page);
      if (logoutStatus === 405) {
        await expect(page.getByRole('button', { name: 'Continue sign-out' })).toBeVisible();
        expect(server.signOutSequence()).toEqual([{ path: '/auth/logout', status: 405 }]);
        await expect(composer(sibling)).toHaveValue('Synthetic private draft');
        await page.getByRole('button', { name: 'Continue sign-out' }).click();
        await expect(page).toHaveURL(`${server.origin}/`);
        await expect(composer(sibling)).toHaveCount(0);
        expect(server.signOutSequence().slice(0, 3)).toEqual([
          { path: '/auth/logout', status: 405 },
          { path: '/auth/logout', status: 303 },
          { path: '/auth/session', status: 401 },
        ]);
        await expect(page.getByRole('button', { name: 'Get Started', exact: true })).toBeVisible();
        return;
      }
      if (logoutStatus !== 303) {
        await expect(
          page.getByRole('heading', { name: 'Sign-out did not complete' }),
        ).toBeVisible();
        await expect(page.getByRole('button', { name: 'Retry sign-out' })).toBeVisible();
        await expect(composer(sibling)).toHaveValue('Synthetic private draft');
        expect(await sibling.evaluate((key) => localStorage.getItem(key), noticeKey)).toBeNull();
        expect(server.signOutSequence()).toEqual([{ path: '/auth/logout', status: logoutStatus }]);
        return;
      }
      await expect(composer(sibling)).toHaveCount(0);
      await expect(page).toHaveURL(`${server.origin}/`);
      await expect
        .poll(() => server.signOutSequence().slice(0, 3))
        .toEqual([
          { path: '/auth/logout', status: 303 },
          { path: '/auth/session', status: 401 },
          { path: '/', status: landingStatus, document: 'document' },
        ]);
    } finally {
      await server.close();
    }
  });
}

test('LOCAL mixed Agent Manager replicas keep sign-out pending until the POST succeeds', async ({
  page,
  context,
  baseURL,
}) => {
  const server = await logoutServer(baseURL!, 405, 200, true);
  const sibling = await context.newPage();
  try {
    await Promise.all([page, sibling].map((tab) => prepare(tab, server.origin)));
    for (const tab of [page, sibling]) await tab.goto(`${server.origin}/agents/agt_contract`);
    await composer(sibling).fill('Synthetic private draft');
    await signOut(page);
    await page.getByRole('button', { name: 'Continue sign-out' }).click();
    const retry = page.getByRole('button', { name: 'Retry sign-out' });
    await expect(retry).toBeVisible();
    await expect(composer(sibling)).toHaveValue('Synthetic private draft');
    expect(server.signOutSequence()).toEqual([
      { path: '/auth/logout', status: 405 },
      { path: '/auth/logout', status: 200 },
    ]);
    await retry.click();
    await expect(page).toHaveURL(`${server.origin}/`);
    await expect(composer(sibling)).toHaveCount(0);
    expect(server.signOutSequence().slice(2, 4)).toEqual([
      { path: '/auth/logout', status: 303 },
      { path: '/auth/session', status: 401 },
    ]);
  } finally {
    await server.close();
  }
});

for (const confirmRemoval of [true, false]) {
  test(`LOCAL standalone sign-out ${confirmRemoval ? 'clears' : 'retains'} per-tab recovery state`, async ({
    page,
    baseURL,
  }) => {
    const server = await logoutServer(baseURL!, 303, 200);
    const retainedState = {
      'cma:agent-transport:v1:identity': JSON.stringify({
        user: 'local-owner',
        epoch: 'test-epoch',
      }),
      'cma:event-gateway:new-channel:v1': JSON.stringify({
        owner: 'local-owner',
        fields: { name: 'Local draft', sources: [] },
        open: true,
      }),
    };
    const marker = 'cma.auth.confirmed-sign-out';
    const keys = [...Object.keys(retainedState), marker];
    const readTabState = () =>
      page.evaluate((names) => names.map((name) => sessionStorage.getItem(name)), keys);
    try {
      await prepare(page, server.origin);
      if (!confirmRemoval) {
        await page.route(`${server.origin}/auth/session`, (route) =>
          route.fulfill({ status: 503, json: { code: 'store_failed' } }),
        );
      }
      await page.goto(`${server.origin}/auth/logout`);
      await page.evaluate((entries) => {
        for (const [key, value] of Object.entries(entries)) sessionStorage.setItem(key, value);
      }, retainedState);
      const confirm = page.getByRole('button', { name: 'Sign out', exact: true });
      await expect(confirm).toBeVisible();
      expect(server.signOutSequence()).toEqual([{ path: '/auth/logout', status: 200 }]);
      expect(await readTabState()).toEqual([...Object.values(retainedState), null]);
      await confirm.click();
      if (confirmRemoval) {
        await expect(page).toHaveURL(`${server.origin}/`);
        await expect.poll(readTabState).toEqual([null, null, null]);
        expect(server.signOutSequence().slice(0, 3)).toEqual([
          { path: '/auth/logout', status: 200 },
          { path: '/auth/logout', status: 303 },
          { path: '/auth/session', status: 401 },
        ]);
      } else {
        await expect(page.getByText('Sign-out did not complete. Try again.')).toBeVisible();
        await expect(confirm).toBeEnabled();
        expect(await readTabState()).toEqual([...Object.values(retainedState), null]);
        expect(await page.evaluate((key) => localStorage.getItem(key), noticeKey)).toBeNull();
      }
    } finally {
      await server.close();
    }
  });
}

for (const width of [390, 1600]) {
  for (const colorScheme of ['light', 'dark'] as const) {
    test(`LOCAL retry failed sign-out at ${width}px in ${colorScheme}`, async ({
      page,
      baseURL,
    }, info) => {
      const server = await logoutServer(baseURL!, 303, 200);
      let logoutAttempts = 0;
      const authRequests: string[] = [];
      try {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript(
          (theme) => localStorage.setItem('cma:appearance', theme),
          colorScheme,
        );
        await prepare(page, server.origin);
        await page.route(`${server.origin}/auth/logout`, (route) => {
          logoutAttempts++;
          return logoutAttempts === 1 ? route.abort('internetdisconnected') : route.continue();
        });
        page.on('request', (request) => {
          const path = new URL(request.url()).pathname;
          if (path === '/auth/logout' || path === '/auth/session') authRequests.push(path);
        });
        await page.goto(`${server.origin}/agents/agt_contract`);
        await expect(composer(page)).toBeVisible();
        if (width === 390) {
          await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
        }
        authRequests.length = 0;
        await signOut(page);

        const retry = page.getByRole('button', { name: 'Retry sign-out' });
        await expect(
          page.getByRole('heading', { name: 'Sign-out did not complete' }),
        ).toBeVisible();
        await expect(page.getByText(/Your session may still be active/)).toBeVisible();
        await expect(composer(page)).toHaveCount(0);
        await page.evaluate(() => window.dispatchEvent(new Event('online')));
        await expect(retry).toBeInViewport();
        await expect(page.locator('html')).toHaveCSS('color-scheme', colorScheme);
        await page.screenshot({ path: info.outputPath('sign-out-error.png') });
        await retry.click();

        await expect(page).toHaveURL(`${server.origin}/`);
        await expect(page.getByRole('button', { name: 'Get Started', exact: true })).toBeVisible();
        expect(logoutAttempts).toBe(2);
        expect(authRequests.slice(0, 3)).toEqual(['/auth/logout', '/auth/logout', '/auth/session']);
        expect(server.signOutSequence().slice(0, 2)).toEqual([
          { path: '/auth/logout', status: 303 },
          { path: '/auth/session', status: 401 },
        ]);
      } finally {
        await server.close();
      }
    });
  }
}

test('LOCAL storage failure still signs out live tabs and masks restored tabs until reverified', async ({
  page,
  context,
  baseURL,
}) => {
  const server = await logoutServer(baseURL!, 303, 200);
  const sibling = await context.newPage();
  const reader = await context.newPage();
  const restored = await context.newPage();
  let release!: () => void;
  const held = new Promise<void>((resolve) => (release = resolve));
  let holdSession = false;
  let heldIdentity!: Request;
  let readStarted = false;
  let restoreCheckStarted = false;
  let releaseRestore!: () => void;
  const heldRestore = new Promise<void>((resolve) => (releaseRestore = resolve));
  try {
    // Use the static landing character in the multi-tab identity check.
    await context.addInitScript(() => {
      Object.defineProperty(window, 'WebGL2RenderingContext', { value: undefined });
    });
    await Promise.all([page, sibling, reader, restored].map((tab) => prepare(tab, server.origin)));
    await page.addInitScript((key) => {
      const setItem = Storage.prototype.setItem;
      Storage.prototype.setItem = function (name, value) {
        if (this === localStorage && name === key) throw new DOMException('', 'QuotaExceededError');
        return setItem.call(this, name, value);
      };
    }, noticeKey);
    await restored.addInitScript((key) => {
      const getItem = Storage.prototype.getItem;
      Storage.prototype.getItem = function (name) {
        if (this === localStorage && name === key) throw new DOMException('', 'SecurityError');
        return getItem.call(this, name);
      };
      Object.defineProperty(window, 'BroadcastChannel', { value: undefined });
    }, noticeKey);
    await sibling.route(`${server.origin}/auth/session`, async (route) => {
      if (!holdSession) return route.continue();
      holdSession = false;
      heldIdentity = route.request();
      await held;
      return route.fulfill({ json: signedIn });
    });
    await reader.route(
      (url) => url.pathname === '/api/v1/sandboxes',
      async (route) => {
        readStarted = true;
        await held;
        return route.fulfill({ json: { items: [] } });
      },
    );
    let holdRestore = false;
    await restored.route(`${server.origin}/auth/session`, async (route) => {
      if (holdRestore) {
        restoreCheckStarted = true;
        await heldRestore;
      }
      return route.continue();
    });
    for (const tab of [page, sibling, restored, reader])
      await tab.goto(`${server.origin}/agents/agt_contract`);
    await composer(sibling).fill('Synthetic private draft');
    await expect(composer(restored)).toBeVisible();
    await expect.poll(() => readStarted).toBe(true);
    const readCancelled = reader.waitForEvent('requestfailed', {
      predicate: (request) => new URL(request.url()).pathname === '/api/v1/sandboxes',
    });
    holdSession = true;
    await sibling.evaluate(() => window.dispatchEvent(new Event('online')));
    await expect.poll(() => heldIdentity !== undefined).toBe(true);
    const lateIdentity = Promise.race([
      sibling.waitForEvent('requestfailed', (request) => request === heldIdentity),
      sibling.waitForEvent('requestfinished', (request) => request === heldIdentity),
    ]);
    await signOut(page);
    await expect(composer(sibling)).toHaveCount(0);
    await expect(reader.getByRole('button', { name: 'Get Started', exact: true })).toBeVisible();
    await readCancelled;
    expect(await sibling.evaluate((key) => localStorage.getItem(key), noticeKey)).toBeNull();
    release();
    const settledIdentity = await lateIdentity;
    const failure = settledIdentity.failure();
    if (failure) {
      expect(failure.errorText).toBe('net::ERR_ABORTED');
    } else {
      expect((await settledIdentity.response())?.status()).toBe(200);
    }
    await expect(sibling.getByRole('button', { name: 'Get Started', exact: true })).toBeVisible();
    await expect(composer(sibling)).toHaveCount(0);
    await expect(composer(restored)).toBeVisible();

    holdRestore = true;
    await restored.evaluate(() =>
      window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true })),
    );
    await expect.poll(() => restoreCheckStarted).toBe(true);
    await expect(composer(restored)).toHaveCount(0);
    const restoreResponse = restored.waitForResponse(`${server.origin}/auth/session`);
    releaseRestore();
    expect((await restoreResponse).status()).toBe(401);
    await expect(restored.getByRole('button', { name: 'Get Started', exact: true })).toBeVisible();
  } finally {
    release();
    releaseRestore();
    await server.close();
  }
});

import { expect, test, type Request } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

const signedIn = {
  authenticated: true,
  subject: 'local-owner',
  display_name: 'Fixture account',
  capabilities: ['use_own_sandboxes', 'create_sandbox', 'delete_own_sandbox'],
};
const revoked = { authenticated: false, silent_sign_in: false };

function latch<T>() {
  let open!: (value: T) => void;
  const ready = new Promise<T>((resolve) => {
    open = resolve;
  });
  return { ready, open };
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const end of ['revocation', 'logout race'] as const) {
      test(`LOCAL renewed browser session followed by ${end} at ${width}px in ${theme}`, async ({
        context,
        page,
        baseURL,
      }) => {
        // Use the static mascot in both tabs while the identity requests race.
        if (end === 'logout race')
          await context.addInitScript(() => {
            Object.defineProperty(window, 'WebGL2RenderingContext', { value: undefined });
          });
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);

        const boundary = new LocalStartup();
        await boundary.route(page, baseURL!);
        const sessionUrl = new URL('/auth/session', baseURL).href;
        const logoutUrl = new URL('/auth/logout', baseURL).href;
        let session = signedIn;
        let active = true;
        let held: { started: (request: Request) => void; released: Promise<void> } | undefined;

        await page.route(sessionUrl, async (route) => {
          const snapshot = active ? session : revoked;
          if (held) {
            const current = held;
            held = undefined;
            current.started(route.request());
            await current.released;
          }
          await route.fulfill({ status: snapshot.authenticated ? 200 : 401, json: snapshot });
        });
        const requestCheck = async () => {
          await page.bringToFront();
          await page.evaluate(() => {
            window.dispatchEvent(new Event('offline'));
            window.dispatchEvent(new Event('online'));
          });
        };
        const holdNextCheck = () => {
          const released = latch<void>();
          let request: Request | undefined;
          held = {
            started: (started) => {
              request = started;
            },
            released: released.ready,
          };
          return {
            async started() {
              await expect.poll(() => request?.method()).toBe('GET');
              if (!request) throw new Error('The account renewal did not start.');
              return request;
            },
            release: released.open,
          };
        };
        const signIn = page
          .getByRole('main')
          .getByRole('button', { name: 'Get Started', exact: true });
        const serviceError = page.getByText(
          /could not verify your sign-in|temporarily unavailable/i,
        );
        const composer = page.getByRole('textbox', { name: 'Message', exact: true });
        const computerOverlay = page.getByRole('dialog', { name: 'Agent panel', exact: true });

        await page.goto('/agents/agt_contract');
        await expect(composer.or(computerOverlay).first()).toBeVisible();
        if (await computerOverlay.isVisible()) {
          await computerOverlay
            .getByRole('button', { name: 'Close computer', exact: true })
            .click();
          await expect(computerOverlay).toBeHidden();
        }
        await expect(composer).toBeEditable();
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        await composer.fill('Unsent work');
        const initialComposer = await composer.elementHandle();
        const renewal = holdNextCheck();
        session = { ...signedIn, display_name: 'Renewed fixture account' };
        try {
          await requestCheck();
          await renewal.started();
          await expect(composer).toHaveValue('Unsent work');
          await composer.fill('Editing during renewal');
        } finally {
          renewal.release();
        }
        const account = page.getByRole('button', {
          name: 'Account menu for Renewed fixture account',
          includeHidden: true,
        });
        await expect(account).toBeAttached();
        expect(await composer.evaluate((node, initial) => node === initial, initialComposer)).toBe(
          true,
        );
        await expect(composer).toHaveValue('Editing during renewal');
        await expect(composer).toBeEditable();
        await expect(serviceError).toHaveCount(0);
        await expect(signIn).toHaveCount(0);

        if (end === 'revocation') {
          active = false;
          await requestCheck();
        } else {
          const sender = await context.newPage();
          const senderBoundary = new LocalStartup();
          await sender.setViewportSize({ width: 1600, height: 900 });
          await senderBoundary.route(sender, baseURL!);
          await sender.route(sessionUrl, (route) =>
            route.fulfill({ status: active ? 200 : 401, json: active ? session : revoked }),
          );
          await sender.route(logoutUrl, async (route) => {
            expect(route.request().method()).toBe('POST');
            expect(route.request().headers()['x-cma-logout']).toBe('1');
            active = false;
            await route.fulfill({ status: 303, headers: { location: '/' } });
          });
          await sender.goto('/agent-manager');
          await sender
            .getByRole('button', { name: 'Account menu for Renewed fixture account' })
            .click();
          const late = holdNextCheck();
          try {
            await requestCheck();
            const heldRequest = await late.started();
            const lateIdentity = Promise.race([
              page.waitForEvent('requestfailed', (request) => request === heldRequest),
              page.waitForEvent('requestfinished', (request) => request === heldRequest),
            ]);
            await sender.bringToFront();
            await sender.getByRole('menuitem', { name: 'Sign out', exact: true }).click();
            await expect(sender).toHaveURL(new URL('/', baseURL).href);
            await expect(
              sender.getByRole('button', { name: 'Get Started', exact: true }),
            ).toBeVisible();
            await expect(signIn).toBeVisible();
            late.release();
            const settledIdentity = await lateIdentity;
            const failure = settledIdentity.failure();
            if (failure) {
              expect(failure.errorText).toBe('net::ERR_ABORTED');
            } else {
              expect((await settledIdentity.response())?.status()).toBe(200);
            }
            await expect(signIn).toBeVisible();
            await expect(composer).toHaveCount(0);
          } finally {
            late.release();
          }
          expect(senderBoundary.errors).toEqual([]);
          expect(senderBoundary.writes).toEqual([]);
          await requestCheck();
        }
        await expect(signIn).toBeVisible();
        await expect(composer).toHaveCount(0);
        await expect(serviceError).toHaveCount(0);
        expect(boundary.errors).toEqual([]);
        expect(boundary.writes).toEqual([]);
      });
    }
  }
}

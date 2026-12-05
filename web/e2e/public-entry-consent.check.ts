import { expect, test, type Page } from '@playwright/test';
import type { Launch, TriggerPreview } from '@cma/client';
import { LocalStartup, localTime, recorded } from './agent-startup-fixtures';
import { verifiedEntryHeaders } from './public-entry-binding.fixture';

const subject = 'local-owner';
const entry = '/t/public_contract/placement_a';
const preview = recorded<TriggerPreview>('triggers.json', 'triggers-preview');
const terms = {
  version: '2026-11-30',
  terms_url: 'https://legal.example.test/terms',
  privacy_url: 'https://legal.example.test/privacy',
};
const answer = 'The first task is complete.';

function latch() {
  let release!: () => void;
  const wait = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { wait, release };
}

async function consentJourney(page: Page, origin: string) {
  const boundary = new LocalStartup();
  const launch: Launch = {
    ...recorded<Launch>('launches.json', 'launch-immediate-create'),
    placement_id: 'placement_a',
  };
  const progressPath = `/api/v1/launches/${launch.id}`;
  const check = latch();
  const acceptance = latch();
  const terminal = latch();
  const starts: { accepted: boolean; key?: string; body: unknown }[] = [];
  const consentWrites: unknown[] = [];
  let signedIn = false;
  let accepted = false;
  let consentChecks = 0;
  let progressReads = 0;
  await boundary.route(page, origin);
  await page.route('**/*', async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    if (url.origin !== origin) return route.fallback();
    const method = request.method();
    switch (url.pathname) {
      case '/auth/session':
        return route.fulfill({
          status: signedIn ? 200 : 401,
          json: {
            authenticated: signedIn,
            legal_terms: terms,
            ...(signedIn
              ? {
                  subject,
                  visitor: true,
                  capabilities: ['launch_triggers', 'use_own_sandboxes'],
                }
              : {}),
          },
        });
      case '/auth/signup-options':
        return route.fulfill({
          json: {
            social_providers: [],
            email_signup: true,
            invite_code_required: false,
            register_available: true,
          },
        });
      case '/auth/login':
        expect(url.searchParams.get('return_to')).toBe(entry);
        signedIn = true;
        return route.fulfill({ status: 303, headers: { location: entry } });
      case '/auth/logout':
        expect(method).toBe('POST');
        signedIn = false;
        return route.fulfill({ status: 303, headers: { location: '/' } });
      case '/api/v1/account/legal-consent':
        if (method === 'PUT') {
          consentWrites.push(request.postDataJSON());
          await acceptance.wait;
          accepted = true;
        } else {
          expect(method).toBe('GET');
          consentChecks += 1;
          await check.wait;
        }
        return route.fulfill({ json: { ...terms, accepted_at: accepted ? localTime : null } });
      case '/api/v1/triggers/public/public_contract':
        return route.fulfill({ json: { ...preview, always_review: true } });
      case '/api/v2/triggers/public/public_contract/launches':
        expect(method).toBe('POST');
        starts.push({
          accepted,
          key: request.headers()['idempotency-key'],
          body: request.postDataJSON(),
        });
        return route.fulfill({
          status: 202,
          headers: verifiedEntryHeaders(request, subject),
          json: launch,
        });
      case progressPath:
        progressReads += 1;
        if (progressReads === 1)
          return route.fulfill({
            status: 503,
            json: { code: 'store_failed', title: 'Synthetic progress read unavailable' },
          });
        if (progressReads === 2) {
          return route.fulfill({ json: launch });
        }
        await terminal.wait;
        return route.fulfill({
          json: {
            ...launch,
            state: 'completed',
            revision: launch.revision + 1,
            resolution: {
              ...launch.resolution,
              agent: { state: 'created', id: boundary.agent.id },
            },
          },
        });
      case `/api/v1/agui/launches/${launch.id}/events`:
        return route.fulfill({ contentType: 'text/event-stream', body: ': progress\n\n' });
      case `/api/v1/agents/${boundary.agent.id}/transcript`:
        return route.fulfill({
          json: {
            agent_id: boundary.agent.id,
            through_seq: 4,
            turns: [
              {
                turn_sequence: 1,
                started_at: localTime,
                owner_message: 'Complete the first task.',
                agent_messages: [answer],
                messages: [
                  { sequence: 3, role: 'assistant', content: answer, appended_at: localTime },
                ],
                outcome: { type: 'completed', at: localTime },
              },
            ],
          },
        });
      default:
        return route.fallback();
    }
  });
  return {
    boundary,
    launch,
    check,
    acceptance,
    terminal,
    starts,
    consentWrites,
    consentChecks: () => consentChecks,
    signIn: () => {
      signedIn = true;
    },
  };
}

type ConsentCase =
  | { choice: 'refuse'; width?: never; theme?: never }
  | { choice: 'accept without starting'; width?: never; theme?: never }
  | { choice: 'accept'; width: number; theme: 'light' | 'dark' };

const cases: ConsentCase[] = [
  { choice: 'refuse' },
  { choice: 'accept without starting' },
  ...[390, 1600].flatMap((width) =>
    (['light', 'dark'] as const).map((theme) => ({ choice: 'accept' as const, width, theme })),
  ),
];

for (const { choice, width, theme } of cases) {
  const variant = width === undefined ? '' : ` at ${width}px in ${theme}`;
  test(`LOCAL public Trigger legal consent: ${choice}${variant}`, async ({
    page,
    baseURL,
  }, info) => {
    if (width !== undefined) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
      await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), theme);
    }
    const flow = await consentJourney(page, baseURL!);
    const review = page.getByRole('dialog', { name: 'Review the terms' });
    const tryIt = page.getByRole('button', { name: 'Try it', exact: true });
    try {
      await page.goto(entry);
      await expect(page.getByRole('heading', { name: preview.title })).toBeVisible();
      await expect(tryIt).toBeEnabled();
      expect(flow.starts).toEqual([]);
      if (choice === 'accept without starting') {
        flow.signIn();
        await page.reload();
      } else {
        await page.getByRole('button', { name: 'Create account' }).press('Enter');
      }
      await expect.poll(flow.consentChecks).toBeGreaterThan(0);
      await expect(page.getByText('Checking the terms', { exact: true })).toBeAttached();
      await expect(page.getByRole('button', { name: 'Try it', includeHidden: true })).toHaveCount(
        0,
      );
      expect(flow.starts).toEqual([]);
      flow.check.release();
      await expect(review).toBeVisible();
      expect(flow.starts).toEqual([]);
      if (choice === 'refuse') {
        await review.getByRole('button', { name: 'Sign out' }).press('Enter');
        await expect(page).toHaveURL(new URL('/', baseURL).href);
        await expect(page.getByRole('button', { name: 'Get Started', exact: true })).toBeVisible();
        expect(flow.consentWrites).toEqual([]);
        expect(flow.starts).toEqual([]);
        flow.signIn();
        await page.goto(entry);
        await review.getByRole('button', { name: 'Accept and continue' }).press('Enter');
        flow.acceptance.release();
        await expect(tryIt).toBeEnabled();
        expect(flow.starts).toEqual([]);
      } else {
        const originalKey =
          choice === 'accept'
            ? await page.evaluate(() => {
                const intent = sessionStorage.getItem('cma:public-intent');
                return intent === null ? undefined : (JSON.parse(intent) as { key: string }).key;
              })
            : undefined;
        await review.getByRole('button', { name: 'Accept and continue' }).press('Enter');
        await expect(review.getByRole('button', { name: 'Accepting…' })).toBeDisabled();
        expect(flow.starts).toEqual([]);
        flow.acceptance.release();
        await expect(review).toHaveCount(0);
        expect(flow.consentWrites).toEqual([{ version: terms.version }]);
        if (choice === 'accept without starting') {
          await expect(tryIt).toBeEnabled();
          await page.reload();
          await expect(tryIt).toBeEnabled();
          expect(flow.starts).toEqual([]);
        } else {
          await expect(page).toHaveURL(new URL(`/launches/${flow.launch.id}`, baseURL).href);
          await expect(page.getByRole('alert')).toBeVisible();
          await page.getByRole('button', { name: 'Try again', exact: true }).press('Enter');
          await expect(page.getByRole('heading', { name: 'Preparing your agent' })).toBeFocused();
          await expect(
            page.getByRole('list', { name: 'Agent provisioning progress' }),
          ).toBeVisible();
          await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
          await page.screenshot({
            path: info.outputPath('recovered-progress.png'),
            animations: 'disabled',
          });
          flow.terminal.release();
          await expect(page).toHaveURL(new URL(`/agents/${flow.boundary.agent.id}`, baseURL).href);
          await expect(page.getByText(answer, { exact: true })).toBeVisible();
          await page.reload();
          await expect(page.getByText(answer, { exact: true })).toBeVisible();
          expect(flow.starts).toEqual([
            {
              accepted: true,
              key: originalKey,
              body: { placement_id: 'placement_a', start_if_ready: true },
            },
          ]);
          expect(originalKey).toBeTruthy();
        }
      }
      expect(flow.boundary.errors).toEqual([]);
      expect(flow.boundary.writes).toEqual([]);
      expect(flow.boundary.unexpected).toEqual([]);
    } finally {
      flow.check.release();
      flow.acceptance.release();
      flow.terminal.release();
    }
  });
}

import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { insideViewport, noEffects } from './resource-lifecycle.fixture';

const dates = ['2026-11-28T08:30:00Z', '2026-11-29T08:30:00Z', '2026-11-29T09:15:00Z'];

for (const [width, theme, timezoneId, expected] of [
  [
    390,
    'light',
    'America/Los_Angeles',
    [
      'Nov 28, 2026, 12:30:00 AM PST',
      'Nov 29, 2026, 12:30:00 AM PST',
      'Nov 29, 2026, 1:15:00 AM PST',
    ],
  ],
  [
    390,
    'dark',
    'Pacific/Honolulu',
    [
      'Nov 27, 2026, 10:30:00 PM HST',
      'Nov 28, 2026, 10:30:00 PM HST',
      'Nov 28, 2026, 11:15:00 PM HST',
    ],
  ],
  [
    1600,
    'light',
    'America/Los_Angeles',
    [
      'Nov 28, 2026, 12:30:00 AM PST',
      'Nov 29, 2026, 12:30:00 AM PST',
      'Nov 29, 2026, 1:15:00 AM PST',
    ],
  ],
  [
    1600,
    'dark',
    'Pacific/Honolulu',
    [
      'Nov 27, 2026, 10:30:00 PM HST',
      'Nov 28, 2026, 10:30:00 PM HST',
      'Nov 28, 2026, 11:15:00 PM HST',
    ],
  ],
] as const) {
  test.describe(`at ${width}px in ${theme}`, () => {
    test.use({ viewport: { width, height: 900 }, locale: 'en-US', timezoneId, colorScheme: theme });
    test.beforeEach(async ({ page }) => {
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
    });

    test('LOCAL Activity dates and pause, prepare and resume progress', async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await page.route(`**/api/v1/sandboxes/${boundary.sandbox.id}/events**`, (route) => {
        expect(route.request().method()).toBe('GET');
        const cursor = new URL(route.request().url()).searchParams.get('cursor');
        return route.fulfill({
          json: dates
            .map((appended_at, index) => ({
              sandbox_id: boundary.sandbox.id,
              seq: index + 1,
              appended_at,
              kind: { type: 'created' },
            }))
            .filter((event) => event.seq > Number(cursor)),
        });
      });
      for (const [status, purpose, phase, label] of [
        ['pausing', 'pause', 'pause_agents', 'Pausing your agents'],
        ['provisioning', undefined, undefined, 'Provisioning'],
        ['reviving', 'revive', 'home_restore', 'Reconnecting your saved home'],
      ] as const) {
        boundary.sandbox = {
          ...boundary.sandbox,
          status,
          lifecycle: {
            pause: { allowed: false },
            revive: { allowed: false },
            operation:
              purpose === 'pause' && phase === 'pause_agents'
                ? { purpose: 'pause', phase: 'pause_agents', started_at: dates[2]! }
                : purpose === 'revive' && phase === 'home_restore'
                  ? { purpose: 'revive', phase: 'home_restore', started_at: dates[2]! }
                  : undefined,
          },
        };
        await page.goto(`/sandboxes/${boundary.sandbox.id}`);
        const activity = page.getByRole('tab', { name: 'Activity', exact: true });
        if (purpose) {
          await page.getByRole('button', { name: 'View progress', exact: true }).press('Enter');
          await expect(activity).toBeFocused();
          await page.keyboard.press('Tab');
          await expect(page.getByRole('region', { name: 'Recorded activity' })).toBeFocused();
        } else {
          await expect(activity).toHaveAttribute('aria-selected', 'true');
        }
        const progress = page.getByRole('region', { name: 'Sandbox progress' });
        await expect(progress.getByText(label, { exact: true }).first()).toBeVisible();
        const background = progress.getByText('This operation continues if you close this page.');
        if (purpose) await expect(background).toBeVisible();
        else await expect(background).toHaveCount(0);
        const records = page.getByRole('region', { name: 'Recorded activity' });
        const timestamps = records.getByRole('time');
        await expect(timestamps).toHaveText(expected);
        for (const [index, date] of dates.entries())
          await expect(timestamps.nth(index)).toHaveAttribute(
            'datetime',
            new Date(date).toISOString(),
          );
        const accessibility = await records.ariaSnapshot();
        for (const time of expected) expect(accessibility).toContain(time);
        expect(accessibility).not.toMatch(/today|yesterday|ago/i);
        expect(
          await records.evaluate((element) => element.scrollWidth <= element.clientWidth),
        ).toBe(true);
      }
      noEffects(boundary);
    });

    test('LOCAL completed paused Agent offers keyboard-accessible configuration guidance', async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      boundary.sandbox = {
        ...boundary.sandbox,
        status: 'paused',
        lifecycle: { pause: { allowed: false }, revive: { allowed: true } },
      };
      boundary.agent = {
        ...boundary.agent,
        status: 'paused',
        sandbox: { ...boundary.agent.sandbox, status: 'paused' },
      };
      await boundary.route(page, baseURL!);
      await page.route(`**/api/v1/agents/${boundary.agent.id}/transcript`, (route) =>
        route.fulfill({
          json: {
            agent_id: boundary.agent.id,
            through_seq: 4,
            turns: [
              {
                turn_sequence: 1,
                started_at: dates[0],
                owner_message: 'Synthetic question',
                agent_messages: ['Synthetic answer'],
                messages: [
                  {
                    sequence: 2,
                    role: 'user',
                    content: 'Synthetic question',
                    appended_at: dates[0],
                  },
                  {
                    sequence: 3,
                    role: 'assistant',
                    content: 'Synthetic answer',
                    appended_at: dates[0],
                  },
                ],
                outcome: { type: 'completed', at: dates[0] },
              },
            ],
          },
        }),
      );
      await page.goto(`/agents/${boundary.agent.id}`);
      await expect(page.getByText('Synthetic answer', { exact: true })).toBeVisible();
      await expect(page.getByText('Turn completed.', { exact: true })).toHaveCount(0);
      const more = page.getByRole('button', { name: 'More Agent actions' });
      await more.press('Enter');
      const prompt = page.getByRole('menuitem', { name: /^Update system prompt/ });
      const skills = page.getByRole('menuitem', { name: /^Update skills/ });
      for (const item of [prompt, skills]) {
        await expect(item).toContainText(
          'The Sandbox is paused. Resume it before updating Agent settings.',
        );
        await expect(item).toHaveAttribute('aria-disabled', 'true');
        await item.press('Enter');
        await expect(item).toBeFocused();
        await expect(page.getByRole('dialog')).toHaveCount(0);
      }
      await insideViewport(page.getByRole('menu', { name: 'More Agent actions' }));
      const resume = page.getByRole('menuitem', { name: /^Open Sandbox to resume/ });
      await expect(resume).toHaveCount(1);
      await expect(resume).toHaveAttribute('href', `/sandboxes/${boundary.sandbox.id}`);
      await resume.press('Enter');
      await expect(
        page.getByRole('heading', { name: boundary.sandbox.name, exact: true }),
      ).toBeFocused();
      await expect(page.getByRole('button', { name: 'Resume', exact: true })).toBeEnabled();
      noEffects(boundary);
    });
  });
}

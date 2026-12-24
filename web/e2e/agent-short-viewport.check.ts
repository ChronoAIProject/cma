import type { AgentTranscript, EffectiveAccess } from '@cma/client';
import { expect, test, type Locator, type Page } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

const draft = Array.from({ length: 12 }, (_, index) => `Draft line ${index + 1}`).join('\n');
const scrolled = (target: Locator) => target.evaluate((element) => element.scrollTop);

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`conversation at ${width}px in ${theme}`, () => {
      test.use({
        viewport: { width, height: 844 },
        colorScheme: theme,
        isMobile: width === 390,
        hasTouch: width === 390,
      });

      test('keeps history usable while composing in a short viewport', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = new LocalAgentV2();
        fixture.append({ type: 'turn_started', turn_sequence: 1 });
        fixture.append({ type: 'message', role: 'user', content: 'Original question' });
        fixture.append({
          type: 'message',
          role: 'assistant',
          content: Array.from({ length: 30 }, (_, index) => `History paragraph ${index + 1}`).join(
            '\n\n',
          ),
        });
        fixture.append({ type: 'turn_completed', turn_sequence: 1 });
        try {
          await page.emulateMedia({ reducedMotion: 'reduce' });
          await fixture.route(page, baseURL!);
          await page.addInitScript(
            (appearance) => localStorage.setItem('cma:appearance', appearance),
            theme,
          );
          await page.goto('/agents/agt_contract');
          const field = page.getByRole('textbox', { name: 'Message', exact: true });
          const send = page.getByRole('button', { name: 'Send message', exact: true });
          const history = page.locator('.agent-surface__conversation');
          await expect(page.getByText('History paragraph 30', { exact: true })).toBeVisible();
          if (width === 390) await field.tap();
          else await field.click();
          await field.fill(draft);
          await expect(send).toBeEnabled();
          await history.evaluate((element) => {
            element.scrollTop = 100;
          });
          await expect.poll(() => scrolled(history)).toBe(100);
          await page.screenshot({ path: info.outputPath('before.png') });

          for (const height of [460, 420, 844]) {
            await page.setViewportSize({ width, height });
            await expect
              .poll(() => history.evaluate((element) => element.clientHeight))
              .toBeGreaterThanOrEqual(64);
            await expect(field).toHaveValue(draft);
            await expect(field).toBeFocused();
            await expect.poll(() => scrolled(history)).toBe(100);
            await expect(field).toBeInViewport();
            await expect(send).toBeInViewport({ ratio: 1 });
            await send.click({ trial: true });
            await expect
              .poll(() =>
                history.evaluate((element) => element.scrollHeight - element.clientHeight),
              )
              .toBeGreaterThan(100);
            await page.screenshot({ path: info.outputPath(`${height}.png`) });
          }
          if (width === 390) {
            // Exercise the keyboard geometry used when the layout viewport keeps its height.
            await page.evaluate(() => {
              const viewport = window.visualViewport!;
              Object.defineProperty(viewport, 'height', { configurable: true, value: 420 });
              viewport.dispatchEvent(new Event('resize'));
            });
            await expect
              .poll(async () => (await send.boundingBox())!.y + (await send.boundingBox())!.height)
              .toBeLessThanOrEqual(420);
            await expect
              .poll(() => history.evaluate((element) => element.clientHeight))
              .toBeGreaterThanOrEqual(64);
            await expect(field).toHaveValue(draft);
            await expect(field).toBeFocused();
            await expect.poll(() => scrolled(history)).toBe(100);
            await page.screenshot({ path: info.outputPath('visual-viewport-only.png') });

            await field.blur();
            await expect
              .poll(async () => {
                const button = (await send.boundingBox())!;
                return button.y + button.height;
              })
              .toBeLessThanOrEqual(420);

            await page.evaluate(() => {
              const viewport = window.visualViewport!;
              Reflect.deleteProperty(viewport, 'height');
              viewport.dispatchEvent(new Event('resize'));
            });
            await expect.poll(async () => (await send.boundingBox())!.y).toBeGreaterThan(420);
            await expect(field).toHaveValue(draft);
            await expect.poll(() => scrolled(history)).toBe(100);
          }
          expect(fixture.writes).toHaveLength(0);
          expect(fixture.errors).toEqual([]);
        } finally {
          await fixture.close(page);
        }
      });
    });
  }
}

const title = 'Shared project review';

/** Somebody else's Agent, which works on `prompt`. */
async function sharedAgent(
  page: Page,
  baseURL: string,
  prompt: string,
  capabilities: EffectiveAccess['capabilities'],
) {
  const fixture = new LocalAgentV2();
  const agent = fixture.boundary.agent;
  const started = new Date().toISOString();
  const turn = { type: 'turn_started', turn_sequence: 1 };
  fixture.boundary.events.push(
    { seq: 1, appended_at: started, kind: turn },
    { seq: 2, appended_at: started, kind: { type: 'owner_message', content: prompt } },
  );
  fixture.append(turn, null, started);
  fixture.append({ type: 'message', role: 'user', content: prompt }, null, started);
  await fixture.route(page, baseURL);
  await page.route('**/api/v1/sandboxes', (route) => route.fulfill({ json: { items: [] } }));
  await page.route(`**/api/v1/agents/${agent.id}`, (route) =>
    route.fulfill({ json: { ...agent, title, status: 'working', access: 'shared' } }),
  );
  await page.route(`**/api/v1/agents/${agent.id}/transcript`, (route) =>
    route.fulfill({
      json: {
        agent_id: agent.id,
        through_seq: 2,
        turns: [
          {
            turn_sequence: 1,
            started_at: started,
            owner_message: prompt,
            agent_messages: [],
            messages: [{ sequence: 2, role: 'user', content: prompt, appended_at: started }],
            outcome: { type: 'active' },
          },
        ],
      } satisfies AgentTranscript,
    }),
  );
  await page.route(`**/api/v1/resource-access/agent/${agent.id}`, (route) =>
    route.fulfill({
      json: {
        capabilities,
        owner: { kind: 'person', is_current_person: false },
        revalidate_at: null,
        policy_revision: 1,
        shared_by: {
          subject: 'another-owner',
          display_name: 'Research collaborator',
          avatar_url: null,
        },
      } satisfies EffectiveAccess,
    }),
  );
  return fixture;
}

test('shows the shared Agent working status once in a compact conversation', async ({
  page,
  baseURL,
}) => {
  const fixture = await sharedAgent(page, baseURL!, 'Inspect the shared project.', [
    'view_details',
    'view_history',
  ]);
  const agent = fixture.boundary.agent;
  try {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.goto(`/agents/${agent.id}`);
    await expect(page.getByRole('heading', { name: title })).toBeVisible();
    await expect(page.getByText(/View-only access/)).toBeVisible();
    const working = page
      .getByRole('main')
      .getByText('Working', { exact: true })
      .filter({ visible: true });
    await expect(working).toHaveCount(2);

    await page.setViewportSize({ width: 250, height: 420 });
    await expect(working).toHaveCount(1);
    await expect(page.getByRole('button', { name: 'View activity' })).toBeVisible();
    await expect(page.locator('[data-active-conversation]')).toHaveCount(0);

    await page.setViewportSize({ width: 390, height: 844 });
    await expect(working).toHaveCount(2);
    expect(fixture.writes).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

test('scrolls the shared conversation with the keys after its last message line is dismissed', async ({
  page,
  baseURL,
}) => {
  const prompt = Array.from({ length: 80 }, (_, line) => `Check line ${line + 1}.`).join('\n\n');
  const fixture = await sharedAgent(page, baseURL!, prompt, [
    'view_details',
    'view_history',
    'interact',
  ]);
  const agent = fixture.boundary.agent;
  try {
    await page.setViewportSize({ width: 1440, height: 844 });
    await page.route(`**/api/v2/agents/${agent.id}/responses`, (route) =>
      route.request().method() === 'POST' ? route.abort() : route.fallback(),
    );
    await page.goto(`/agents/${agent.id}`);
    const box = page.getByRole('textbox', { name: 'Message', exact: true });
    await box.fill('Then write a summary.');
    await box.press('Enter');
    // Safari does not give the focus to a button that is clicked, so this uses the keyboard.
    await page.getByRole('button', { name: 'Dismiss', exact: true }).press('Enter');
    const conversation = page.getByRole('group', { name: 'Conversation', exact: true });
    await expect(conversation).toBeFocused();
    await conversation.evaluate((element) => void (element.scrollTop = 0));
    await page.keyboard.press('PageDown');
    await expect.poll(() => scrolled(conversation)).toBeGreaterThan(100);
  } finally {
    await fixture.close(page);
  }
});

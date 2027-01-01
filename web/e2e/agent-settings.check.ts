import { test, expect } from '@playwright/test';
import { capture } from './agent-settings-layout.fixture';
import './agent-settings-lifecycle.cases';
import './access-approval-saved.cases';
import './access-request-missing.cases';
import './access-approval-history.cases';
import './access-outcome-expiry.cases';
import './agent-settings-model-refresh.cases';
import './agent-settings-recovery.cases';
import { LocalStartup } from './agent-startup-fixtures';

test('LOCAL composer settings and message feedback remain usable across screen sizes and reload', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  const votes = new Map<string, 'up' | 'down'>();
  await page.route('**/api/v1/agents/agt_contract/message-feedback*', (route) =>
    route.fulfill({
      json: {
        items: [...votes].map(([message_id, vote]) => ({ message_id, vote })),
        next: null,
      },
    }),
  );
  await page.route('**/api/v1/agents/agt_contract/messages/*/feedback', (route) => {
    const id = decodeURIComponent(new URL(route.request().url()).pathname.split('/').at(-2)!);
    if (route.request().method() === 'GET')
      return route.fulfill({
        json: {
          viewer_id: 'local-owner',
          agent_id: 'agt_contract',
          message_id: id,
          vote: votes.get(id) ?? null,
          version: 2,
          reasons: [],
          comment: '',
          updated_at: null,
          request_id: null,
        },
      });
    expect(route.request().method()).toBe('PUT');
    const { vote } = route.request().postDataJSON() as { vote: 'up' | 'down' | null };
    if (vote === null) votes.delete(id);
    else votes.set(id, vote);
    return route.fulfill({ json: { message_id: id, vote } });
  });
  await page.route('**/api/v1/agents/agt_contract/models', (route) =>
    route.fulfill({ json: { models: [{ id: 'gpt-6', label: 'GPT-6', available: true }] } }),
  );
  await page.route('**/api/v1/agents/agt_contract/transcript', (route) =>
    route.fulfill({
      json: {
        agent_id: 'agt_contract',
        through_seq: 4,
        turns: [
          {
            turn_sequence: 1,
            started_at: '2026-10-20T16:30:00Z',
            owner_message: 'Review the implementation.',
            agent_messages: ['The implementation preserves the original Agent conversation.'],
            messages: [
              {
                sequence: 2,
                role: 'user',
                content: 'Review the implementation.',
                appended_at: '2026-10-20T16:30:00Z',
              },
              {
                sequence: 3,
                role: 'assistant',
                content: 'The implementation preserves the original Agent conversation.',
                appended_at: '2026-10-20T16:31:00Z',
              },
            ],
            outcome: { type: 'completed', at: '2026-10-20T16:31:01Z' },
          },
        ],
      },
    }),
  );
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto('/agents/agt_contract');
  const composer = page.getByRole('form', { name: 'Message Agent' });

  await expect(composer.getByRole('button', { name: /^Model and reasoning effort:/ })).toHaveText(
    'gpt-6 High',
  );
  const reply = page.getByRole('article', { name: 'Chrono Agent' });
  await expect(reply.locator('time')).toHaveAttribute('datetime', '2026-10-20T16:31:00Z');
  await expect(reply.locator('time')).toBeVisible();
  await expect(reply.locator('time')).not.toContainText('SGT');
  await page.getByRole('textbox', { name: 'Message' }).fill('Preserve my unsent draft');
  const actions = reply.getByRole('group', { name: 'Message actions' });
  await page.mouse.move(0, 0);
  await expect(actions).toHaveCSS('opacity', '1');
  await expect(reply.locator('time')).toHaveCSS('opacity', '0');
  await reply.hover();
  await expect(actions).toHaveCSS('opacity', '1');
  await expect(reply.locator('time')).toHaveCSS('opacity', '1');
  await reply.getByRole('button', { name: 'Helpful' }).click();
  await expect(reply.getByRole('button', { name: 'Helpful' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await reply.getByRole('button', { name: 'Needs improvement' }).click();
  await expect(reply.getByRole('button', { name: 'Helpful' })).toHaveAttribute(
    'aria-pressed',
    'false',
  );
  await expect(reply.getByRole('button', { name: 'Needs improvement' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await page
    .getByRole('dialog', { name: 'Reasons for improvement' })
    .getByRole('button', { name: 'Close', exact: true })
    .click();
  for (const width of [1440, 768, 390, 320]) {
    await page.setViewportSize({ width, height: 1000 });
    await expect(
      composer.getByRole('button', { name: 'Permission mode', exact: true }),
    ).toBeVisible();
    await expect
      .poll(() =>
        composer.evaluate((element) => {
          const bounds = element.getBoundingClientRect();
          return bounds.left >= 0 && bounds.right <= innerWidth && bounds.width > 0;
        }),
      )
      .toBe(true);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1)).toBe(
      true,
    );
    expect(await composer.evaluate((form) => form.scrollWidth <= form.clientWidth + 1)).toBe(true);
    await expect(page.getByRole('textbox', { name: 'Message' })).toHaveValue(
      'Preserve my unsent draft',
    );
    await page.screenshot({
      path: info.outputPath(`composer-feedback-${width}.png`),
      fullPage: true,
      animations: 'disabled',
    });
  }
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect(reply.locator('time')).toHaveCSS('transition-duration', '0s');
  expect(await actions.evaluate((element) => getComputedStyle(element).transitionDuration)).toBe(
    '0s',
  );
  await page.reload();
  await expect(reply.getByRole('button', { name: 'Needs improvement' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

test('LOCAL composer settings apply only after a confirmed runtime response and replay an uncertain command', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  const settings = {
    model: 'gpt-6',
    reasoning_effort: 'high',
    permission_mode: 'autonomous',
    pending: false,
  };
  await page.route('**/api/v1/agents/agt_contract/models', (route) =>
    route.fulfill({ json: { models: [{ id: 'gpt-6', label: 'GPT-6', available: true }] } }),
  );
  await page.route('**/api/v1/agents/agt_contract/skills', (route) =>
    route.fulfill({ json: { items: [], pending: false, can_install: true } }),
  );
  const writes: { key?: string; body: unknown }[] = [];
  await page.route('**/api/agent-manager/v1/agents/agt_contract/settings', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: settings });
    writes.push({
      key: route.request().headers()['idempotency-key'],
      body: route.request().postDataJSON(),
    });
    if (writes.length === 2) return route.abort('connectionfailed');
    Object.assign(settings, route.request().postDataJSON());
    return route.fulfill({ json: settings });
  });
  await page.goto('/agents/agt_contract');
  const details = page.getByRole('form', { name: 'Message Agent' });

  const chip = details.getByRole('button', { name: /^Model and reasoning effort:/ });
  await expect(chip).toHaveText('gpt-6 High');
  await expect(chip).not.toHaveAttribute('aria-controls', /.+/);
  await chip.click();
  const card = page.getByRole('dialog', { name: 'Model and reasoning effort' });
  await expect(card).toHaveAttribute('id', /.+/);
  const cardId = await card.getAttribute('id');
  if (!cardId) throw new Error('Expected the model dialog ID');
  await expect(chip).toHaveAttribute('aria-controls', cardId);
  const effort = card.getByRole('slider', { name: 'Reasoning effort' });
  await expect(effort).toBeFocused();
  await effort.press('ArrowLeft');
  await expect(effort).toHaveAttribute('aria-valuetext', 'Medium');
  await effort.press('Escape');
  await expect(card).toHaveCount(0);
  await expect(chip).not.toHaveAttribute('aria-controls', /.+/);
  await expect(chip).toHaveText('GPT-6 Medium');
  await expect.poll(() => writes.length).toBe(1);
  expect(writes[0]?.body).toEqual({
    model: 'gpt-6',
    reasoning_effort: 'medium',
    permission_mode: 'autonomous',
  });
  await details.getByRole('button', { name: 'Permission mode', exact: true }).click();
  await page.getByRole('menuitemradio', { name: 'Guarded', exact: true }).click();
  await details.getByRole('button', { name: 'Apply settings', exact: true }).click();
  await expect(details.getByRole('button', { name: 'Retry settings update' })).toBeEnabled();
  await expect(
    details.getByRole('button', { name: 'Permission mode', exact: true }),
  ).toBeDisabled();
  await chip.click();
  await expect(card).toHaveAttribute('id', cardId);
  await expect(chip).toHaveAttribute('aria-controls', cardId);
  await expect(
    card.getByRole('radiogroup', { name: 'Model' }).getByRole('radio', { checked: true }),
  ).toBeDisabled();
  await expect(effort).toHaveAttribute('aria-disabled', 'true');
  await effort.press('Escape');
  await expect(details.getByText('Settings applied to this Agent.')).toHaveCount(0);
  await details.getByRole('button', { name: 'Retry settings update' }).click();
  await expect(details.getByText('Settings applied to this Agent.')).toBeVisible();
  expect(writes).toHaveLength(3);
  expect(writes[2]).toEqual(writes[1]);
  expect(writes[1]?.body).toEqual({
    model: 'gpt-6',
    reasoning_effort: 'medium',
    permission_mode: 'guarded',
  });
  expect(writes[0]?.key).toBeTruthy();
  expect(writes[1]?.key).toBeTruthy();
  expect(writes[1]?.key).not.toBe(writes[0]?.key);
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

test('LOCAL composer and Details use model and skill catalogs in responsive containers and confirms stop progress', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  const settings = { model: 'gpt-6', reasoning_effort: 'high', permission_mode: 'autonomous' };
  await page.route('**/api/agent-manager/v1/agents/agt_contract/settings', (route) => {
    if (route.request().method() === 'PATCH')
      Object.assign(settings, route.request().postDataJSON());
    return route.fulfill({ json: { ...settings, pending: false } });
  });
  await page.route('**/api/v1/agents/agt_contract/models', (route) =>
    route.fulfill({
      json: {
        models: [
          { id: 'gpt-6', label: 'GPT-6', available: true },
          { id: 'fast-model', label: 'Fast model', available: true },
        ],
      },
    }),
  );
  await page.route('**/api/v1/profile-authoring/services', (route) =>
    route.fulfill({
      json: Array.from({ length: 105 }, (_, i) => ({
        id: `service-${i}`,
        name: `Accessible service ${i}`,
        description: 'A service available to this account.',
      })),
    }),
  );
  await page.route('**/api/v1/profile-authoring/skills*', (route) =>
    route.fulfill({
      json: {
        items: Array.from({ length: 20 }, (_, i) => ({
          id: `skill-${i}`,
          name: `Skill ${i}`,
          description: 'An Ornn skill available to this account.',
          versions: ['1.2', '1.1'],
        })),
      },
    }),
  );
  let skillStatus: 'pending' | 'installed' | undefined;
  const installs: { key?: string; body: unknown }[] = [];
  await page.route('**/api/v1/agents/agt_contract/skills', (route) => {
    if (route.request().method() === 'POST') {
      installs.push({
        key: route.request().headers()['idempotency-key'],
        body: route.request().postDataJSON(),
      });
      skillStatus = 'pending';
    }
    return route.fulfill({
      status: route.request().method() === 'POST' ? 202 : 200,
      json: {
        items: skillStatus
          ? [{ id: 'skill-0', version: '1.2', source: 'ornn', status: skillStatus }]
          : [],
        pending: skillStatus === 'pending',
        can_install: skillStatus !== 'pending',
      },
    });
  });
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto('/agents/agt_contract');
  const composer = page.getByRole('form', { name: 'Message Agent' });

  const chip = composer.getByRole('button', { name: /^Model and reasoning effort:/ });
  await expect(chip).toHaveText('gpt-6 High');
  await chip.click();
  const card = page.getByRole('dialog', { name: 'Model and reasoning effort' });
  const fast = card
    .getByRole('radiogroup', { name: 'Model' })
    .getByRole('radio', { name: 'Fast model', exact: true });
  await fast.check();
  await expect(fast).toBeChecked();
  await expect(chip).toHaveText('Fast model High');
  await expect.poll(() => settings.model).toBe('fast-model');
  await page.keyboard.press('Escape');
  await expect(card).toHaveCount(0);
  await expect(page.getByRole('link', { name: /^Sandbox ·/ })).toHaveAttribute(
    'href',
    '/sandboxes/sbx_route',
  );
  await page.getByRole('button', { name: 'More Agent actions' }).click();
  await page.getByRole('menuitem', { name: /^Update skills/ }).click();
  const details = page.getByRole('dialog', { name: 'Choose skills' });
  await expect(details.getByRole('radiogroup', { name: 'Model', exact: true })).toHaveCount(0);
  const installSkill = details.getByRole('button', { name: 'Install Skill 0', exact: true });
  const catalogue = details.getByRole('list', { name: 'Available Ornn skills' });
  await expect(catalogue.getByRole('listitem')).toHaveCount(20);
  await expect(installSkill).toBeVisible();
  const disclosure = details.getByText('Add skills', { exact: true });
  await disclosure.click();
  await expect(installSkill).toBeHidden();
  await disclosure.click();
  await expect(installSkill).toBeVisible();
  for (const width of [1440, 390, 320]) {
    await page.setViewportSize({ width, height: 1000 });
    await expect(details).toBeVisible();
    await details
      .getByRole('heading', { name: 'Choose skills', exact: true })
      .scrollIntoViewIfNeeded();
    // The panel is the one scroll region; the catalogue grows inside it.
    expect(
      await catalogue.evaluate(
        (el) => el.scrollHeight <= el.clientHeight + 1 && el.scrollWidth <= el.clientWidth + 1,
      ),
    ).toBe(true);
    const scroller = width <= 480 ? details : details.locator('.modal__body');
    expect(await scroller.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true);
    expect(await details.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
    await page.screenshot({
      path: info.outputPath(`details-catalogs-${width}.png`),
      fullPage: true,
      animations: 'disabled',
    });
    await details
      .getByRole('list', { name: 'Available Ornn skills', exact: true })
      .scrollIntoViewIfNeeded();
    await page.screenshot({
      path: info.outputPath(`details-skills-${width}.png`),
      fullPage: true,
      animations: 'disabled',
    });
  }
  await details.getByRole('button', { name: 'Install Skill 0', exact: true }).click();
  await expect(details.getByText('Waiting for the Agent to confirm installation.')).toBeVisible();
  await expect(details.getByText('1.2 · Installed', { exact: true })).toHaveCount(0);
  skillStatus = 'installed';
  await expect(details.getByText('1.2 · Installed', { exact: true })).toBeVisible();
  expect(installs).toHaveLength(1);
  expect(installs[0]?.body).toEqual({ id: 'skill-0', version: '1.2' });
  expect(installs[0]?.key).toBeTruthy();
  await page.setViewportSize({ width: 1440, height: 1000 });
  await details.getByRole('button', { name: 'Close', exact: true }).click();
  let stops = 0;
  await page.route('**/api/v1/agents/agt_contract/stop', (route) => {
    stops++;
    return route.fulfill({ status: 202, body: '' });
  });
  await page
    .locator('.tree-row[data-node-id="agent:agt_contract"]')
    .getByRole('button', { name: /Options for/ })
    .click();
  await page.getByRole('menuitem', { name: 'Stop', exact: true }).click();
  expect(stops).toBe(0);
  await page.getByRole('button', { name: 'Stop Agent', exact: true }).click();
  await expect(page.getByRole('dialog', { name: 'Stopping Agent' })).toBeVisible();
  await expect(page.getByText('Accepted', { exact: true })).toBeVisible();
  expect(stops).toBe(1);
  await expect(page.getByRole('dialog', { name: 'Agent stopped', exact: true })).toHaveCount(0);
  boundary.agent = { ...boundary.agent, status: 'stopped' };
  await expect(page.getByRole('dialog', { name: 'Agent stopped', exact: true })).toBeVisible();
  await capture(page, info, 'stop-confirmed');
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

for (const colorScheme of ['dark', 'light'] as const) {
  test(`LOCAL prompt action explains unsupported runtime before opening an editor in ${colorScheme}`, async ({
    page,
    baseURL,
  }, info) => {
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    await page.emulateMedia({ colorScheme });
    await page.addInitScript((theme) => localStorage.setItem('cma:appearance', theme), colorScheme);
    let supported = false;
    let reads = 0;
    const writes: string[] = [];
    await page.route('**/api/v1/agents/agt_contract/preferences', (route) => {
      if (route.request().method() !== 'GET') {
        writes.push(route.request().method());
        return route.abort();
      }
      reads += 1;
      return route.fulfill({
        json: {
          revision: 0,
          system_prompt: 'Synthetic instructions',
          prompt_pending: false,
          prompt_supported: supported,
        },
      });
    });
    await page.goto('/agents/agt_contract');
    const more = page.getByRole('button', { name: 'More Agent actions', exact: true });
    await more.click();
    const prompt = page.getByRole('menuitem', { name: /^Update system prompt/ });
    await expect(prompt).toContainText('This runtime does not support system prompt updates.');
    await expect(prompt).toHaveAttribute('aria-disabled', 'true');
    await prompt.focus();
    await page.keyboard.press('Enter');
    await expect(page.getByRole('dialog', { name: 'Update system prompt' })).toHaveCount(0);
    expect(reads).toBe(1);
    expect(writes).toEqual([]);
    await capture(page, info, `prompt-unsupported-${colorScheme}`, page.getByRole('menu'));
    await page.keyboard.press('Escape');
    supported = true;
    await more.click();
    await expect(prompt).toHaveAttribute('aria-disabled', 'false');
    await prompt.click();
    await expect(page.getByRole('textbox', { name: 'Agent system prompt' })).toBeEditable();
    expect(writes).toEqual([]);
  });
}

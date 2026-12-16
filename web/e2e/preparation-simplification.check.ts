import { expect, test } from '@playwright/test';
import { acceptedAt, preparationFixture, progressAt } from './preparation-simplification.fixture';

const original = '  Original request 中文\n' + 'Keep this exact line and its spacing.\n'.repeat(8);
const followup = '  Separate follow-up 草稿\nNever send automatically  ';

test('LOCAL desktop setup keeps the header, reading width and composer in place', async ({
  page,
  baseURL,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.emulateMedia({ reducedMotion: 'reduce' });
  const local = await preparationFixture(page, baseURL!);
  await page.route('**/api/v1/agui/events?*', () => {});
  await page.goto('/agent-manager');
  await page
    .getByRole('textbox', { name: 'Your task', exact: true })
    .fill('Review the sample plan.');
  await page.getByRole('button', { name: 'Start task', exact: true }).click();
  const geometry = () =>
    page.evaluate(() => {
      const preparation = [...document.querySelectorAll('[data-preparation-frame]')].find(
        (element) => element.getClientRects().length > 0,
      );
      const ready = document.querySelector('[data-active-conversation]');
      const header = preparation?.querySelector('header') ?? ready?.querySelector('header');
      const composer =
        preparation?.querySelector('[data-preparation-composer]') ??
        ready?.querySelector('.agent-composer__box');
      const column =
        preparation?.querySelector('[data-preparation-column]') ??
        ready?.querySelector('.message-stream');
      if (!header || !composer || !column) return null;
      const bounds = header.getBoundingClientRect();
      const reading = column.getBoundingClientRect();
      const padding = getComputedStyle(column);
      return {
        header: [bounds.x, bounds.y, bounds.width, bounds.height],
        composerTop: composer.getBoundingClientRect().y,
        columnWidth:
          reading.width - parseFloat(padding.paddingLeft) - parseFloat(padding.paddingRight),
      };
    });
  await expect.poll(geometry).not.toBeNull();
  const start = await geometry();
  for (let ms = 250; ms <= 16_000; ms += 250) {
    if (ms === 4_000) local.bind();
    if (ms === 9_000) local.complete();
    await page.clock.runFor(250);
    expect(await geometry(), `Geometry at ${ms} ms`).toEqual(start);
    if (await page.getByRole('textbox', { name: 'Message', exact: true }).isVisible()) break;
  }
  await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeVisible();
  await expect(page.getByText(/removes the environment and all Agents/)).toHaveCount(0);
  expect(local.creates).toHaveLength(1);
});

for (const [width, theme] of [
  [1440, 'light'],
  [390, 'dark'],
] as const) {
  test(`LOCAL task and preparation textareas grow and shrink at ${width}px in ${theme}`, async ({
    page,
    baseURL,
  }) => {
    const viewportHeight = width === 390 ? 844 : 900;
    await page.setViewportSize({ width, height: viewportHeight });
    await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
    const local = await preparationFixture(page, baseURL!);
    await page.goto('/agent-manager');
    const task = page.getByRole('textbox', { name: 'Your task' });
    const composer = page.locator('.task-home__composer');
    const draft = page.getByRole('textbox', { name: 'Follow-up message' });
    const height = (field: typeof task) =>
      field.evaluate((node) => node.getBoundingClientRect().height);
    const taskHeight = () =>
      task.evaluate((node) => {
        const panel = node.closest('.task-home__composer');
        if (!panel) throw new Error('Expected a task composer');
        return (
          node.getBoundingClientRect().bottom - panel.getBoundingClientRect().top - panel.clientTop
        );
      });
    const minHeight = width === 390 ? 84 : 96;
    const followupMinHeight = width === 390 ? minHeight : 72;
    const longText = 'One line of a synthetic draft.\n'.repeat(30);

    await expect.poll(taskHeight).toBe(minHeight);
    const resting = await composer.evaluate((node) => {
      const style = getComputedStyle(node);
      return { border: style.borderColor, shadow: style.boxShadow };
    });
    await task.fill(
      'Review the sample.\nWrite a draft.\nCheck the wording.\nFinish by proofreading',
    );
    const fourLines = await task.evaluate((node) => {
      const style = getComputedStyle(node);
      const textEnd = Number.parseFloat(style.paddingTop) + 4 * Number.parseFloat(style.lineHeight);
      return { inset: node.clientHeight - textEnd, fits: node.scrollHeight === node.clientHeight };
    });
    expect(fourLines.inset).toBeGreaterThanOrEqual(12);
    expect(fourLines.fits).toBe(true);
    await expect.poll(taskHeight).toBe(132);
    await task.fill(Array.from({ length: 30 }, (_, i) => `Draft line ${i + 1}`).join('\n'));
    await expect
      .poll(async () => Math.round(await taskHeight()))
      .toBe(Math.round(viewportHeight * 0.4));
    const scrolled = await task.evaluate((node) => {
      node.scrollTop = node.scrollHeight;
      const panel = node.closest('.task-home__composer');
      if (!panel) throw new Error('Expected a task composer');
      return {
        scroll: node.scrollTop,
        inset:
          node.getBoundingClientRect().top - panel.getBoundingClientRect().top - panel.clientTop,
      };
    });
    expect(scrolled.scroll).toBeGreaterThan(0);
    expect(scrolled.inset).toBe(16);
    await expect(task).toHaveCSS('padding-bottom', '12px');
    await expect(composer).toHaveCSS('border-color', resting.border);
    await expect(composer).toHaveCSS('outline-style', 'none');
    await expect(composer).not.toHaveCSS('box-shadow', resting.shadow);
    await page.emulateMedia({ forcedColors: 'active' });
    await expect(composer).toHaveCSS('outline-style', 'solid');
    await expect(composer).toHaveCSS('outline-width', '2px');
    await expect(composer).toHaveCSS('outline-offset', '2px');
    await page.emulateMedia({ forcedColors: 'none' });
    await task.fill('Start a sample task.');
    await expect.poll(taskHeight).toBe(minHeight);
    await page.getByRole('button', { name: 'Start task', exact: true }).click();
    await expect.poll(() => height(draft)).toBe(followupMinHeight);
    await draft.fill(longText);
    await expect.poll(() => height(draft)).toBe(240);
    await expect
      .poll(() => draft.evaluate((node) => node.scrollHeight - node.clientHeight))
      .toBeGreaterThan(0);
    await page.clock.runFor(250);
    await page.reload();
    await expect(draft).toHaveValue(longText);
    await expect.poll(() => height(draft)).toBe(240);
    await page.setViewportSize({ width, height: 250 });
    await expect.poll(() => height(draft)).toBe(80);
    await draft.fill('');
    await expect.poll(() => height(draft)).toBe(80);
    await page.setViewportSize({ width, height: 900 });
    await expect.poll(() => height(draft)).toBe(followupMinHeight);
    await expect(page.getByRole('button', { name: 'Send', exact: true })).toBeDisabled();
    expect(local.creates).toHaveLength(1);
    expect(local.boundary.writes).toEqual([]);
  });
}

for (const theme of ['dark', 'light']) {
  for (const width of [1440, 390, 320]) {
    test(`LOCAL preparation ${theme} ${width} keeps original bytes and reloadable unsent follow-up across binding`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const local = await preparationFixture(page, baseURL!);
      await page.goto('/agent-manager');
      await page.getByLabel('Your task', { exact: true }).fill(original);
      await page.getByRole('button', { name: 'Start task', exact: true }).click();
      const preparation = page.getByRole('region', { name: 'Task preparation', exact: true });
      await expect(
        preparation.getByRole('heading', { name: 'Untitled task', exact: true }),
      ).toBeVisible();
      const setupDetails = preparation.getByText('Setup details', { exact: true });
      await setupDetails.click();
      await expect(preparation.locator(`time[datetime="${acceptedAt}"]`)).toBeVisible();
      await expect(preparation.locator(`time[datetime="${progressAt}"]`)).toBeVisible();
      await expect(preparation.locator('.agent-mascot__poster')).toHaveCount(1);
      await expect(preparation.locator('.agent-mascot__sprite')).toHaveCount(0);
      const message = preparation.getByRole('region', { name: 'Original request' });
      await message.getByRole('button', { name: 'Show more' }).click();
      expect(await message.locator('p').textContent()).toBe(original);
      const input = page.getByRole('textbox', { name: 'Follow-up message', exact: true });
      await expect(preparation.getByText('Follow-up draft', { exact: true })).toHaveCount(0);
      await input.fill(followup);
      await input.press('Control+Enter');
      await input.press('Meta+Enter');
      await expect(page.getByRole('button', { name: 'Send', exact: true })).toBeDisabled();
      const request = structuredClone(local.creates);
      expect(request).toHaveLength(1);
      expect(JSON.parse(request[0]!.body).initial_message).toBe(original);
      await page.clock.runFor(250);
      await setupDetails.click();
      await page.screenshot({
        path: info.outputPath(`preparation-before-id-${theme}-${width}.png`),
        animations: 'disabled',
      });
      await page.reload();
      await expect(input).toHaveValue(followup);
      await setupDetails.click();
      await expect(preparation.locator(`time[datetime="${acceptedAt}"]`)).toBeVisible();
      expect(local.creates).toEqual(request);
      local.bind();
      await page.clock.runFor(1500);
      await expect(page).toHaveURL(new RegExp(`/agents/${local.boundary.agent.id}$`));
      await expect(page.getByRole('region', { name: 'Task preparation', exact: true })).toHaveCount(
        1,
      );
      await expect(input).toHaveValue(followup);
      await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toHaveCount(0);
      await setupDetails.click();
      await expect(page.getByRole('region', { name: 'Agent provisioning progress' })).toBeVisible();
      await setupDetails.click();
      await page.screenshot({
        path: info.outputPath(`preparation-bound-${theme}-${width}.png`),
        animations: 'disabled',
      });
      local.complete();
      await page.clock.runFor(3000);
      const messageDraft = page.getByRole('textbox', { name: 'Message', exact: true });
      await expect(messageDraft).toHaveValue(followup);
      await expect(preparation).toHaveCount(0);
      await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled();
      expect(local.creates).toEqual(request);
      expect(local.boundary.writes).toEqual([]);
      expect(local.boundary.errors).toEqual([]);
      expect(local.boundary.unexpected).toEqual([]);
    });
  }
  for (const state of ['stalled', 'failed', 'read-error'] as const) {
    test(`LOCAL preparation ${theme} ${state} retains known times, original request and independent draft`, async ({
      page,
      baseURL,
    }, info) => {
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const local = await preparationFixture(page, baseURL!);
      await page.goto('/agent-manager');
      await page.getByLabel('Your task', { exact: true }).fill(original);
      await page.getByRole('button', { name: 'Start task', exact: true }).click();
      const preparation = page.getByRole('region', { name: 'Task preparation', exact: true });
      await preparation.getByText('Setup details', { exact: true }).click();
      await expect(preparation.locator(`time[datetime="${acceptedAt}"]`)).toBeVisible();
      await page.getByRole('textbox', { name: 'Follow-up message', exact: true }).fill(followup);
      const request = structuredClone(local.creates);
      if (state === 'stalled') local.stall();
      else if (state === 'failed') local.fail();
      else local.readError(true);
      await page.clock.runFor(2000);
      const title =
        state === 'stalled'
          ? 'Setup is taking longer than expected'
          : state === 'failed'
            ? 'Setup needs attention'
            : 'Setup updates interrupted';
      await expect(preparation.getByRole('heading', { name: title, exact: true })).toBeVisible();
      await expect(preparation.locator(`time[datetime="${acceptedAt}"]`)).toBeVisible();
      await expect(preparation.locator(`time[datetime="${progressAt}"]`)).toBeVisible();
      await expect(preparation.getByRole('button', { name: 'Send', exact: true })).toBeDisabled();
      await expect(
        page.getByRole('textbox', { name: 'Follow-up message', exact: true }),
      ).toHaveValue(followup);
      await expect(preparation.locator('.agent-mascot__poster')).toHaveCount(1);
      await expect(preparation.locator('.agent-mascot__sprite')).toHaveCount(0);
      if (state === 'failed')
        await expect(
          preparation
            .getByRole('alert')
            .filter({ hasText: 'Synthetic current setup failure' })
            .first(),
        ).toBeVisible();
      await page.screenshot({
        path: info.outputPath(`preparation-${state}-${theme}.png`),
        fullPage: true,
      });
      expect(local.creates).toEqual(request);
      expect(local.boundary.writes).toEqual([]);
      expect(local.boundary.errors).toEqual([]);
      expect(local.boundary.unexpected).toEqual([]);
    });
  }
}

test('LOCAL saved follow-up stays resizable beside an independent message', async ({
  page,
  baseURL,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const local = await preparationFixture(page, baseURL!);
  const independent = 'Independent message draft';
  const savedText = 'Keep the first line.\nKeep the second line.\nReview this later.';
  const agentId = local.boundary.agent.id;
  await page.addInitScript(
    ({ agentId, independent }) => {
      const owner = 'local-owner';
      const key = 'cma:agent-draft:' + JSON.stringify([location.origin, owner, agentId]);
      sessionStorage.setItem(
        key,
        JSON.stringify({
          version: 1,
          owner,
          agentId,
          revision: 'existing-draft',
          text: independent,
          attachments: [],
        }),
      );
    },
    { agentId, independent },
  );
  await page.goto('/agent-manager');
  await page.getByRole('textbox', { name: 'Your task' }).fill('Review a sample project.');
  await page.getByRole('button', { name: 'Start task', exact: true }).click();
  await page.getByRole('textbox', { name: 'Follow-up message' }).fill(savedText);
  await page.clock.runFor(250);
  local.bind();
  await expect(page).toHaveURL(new RegExp(`/agents/${agentId}$`));
  local.complete();
  await page.clock.runFor(3_000);
  const saved = page.getByRole('textbox', { name: 'Saved follow-up draft' });
  await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toHaveValue(
    independent,
  );
  await expect(saved).toHaveValue(savedText);
  await expect(saved).toHaveAttribute('readonly', '');
  await expect(saved).toHaveCSS('min-height', '96px');
  await expect(saved).toHaveCSS('resize', 'vertical');
  await expect(page.getByRole('button', { name: 'Move draft to message' })).toBeDisabled();
  expect(local.boundary.writes).toEqual([]);
});

test('LOCAL preparation keeps one visible mascot animating and falls back to its poster on reduced motion', async ({
  page,
  baseURL,
}) => {
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  const local = await preparationFixture(page, baseURL!);
  await page.goto('/agent-manager');
  await page.getByLabel('Your task', { exact: true }).fill(original);
  await page.getByRole('button', { name: 'Start task', exact: true }).click();
  const preparation = page.getByRole('region', { name: 'Task preparation', exact: true });
  await preparation.getByText('Setup details', { exact: true }).click();
  const current = preparation
    .getByRole('list', { name: 'Agent setup steps' })
    .locator('[aria-current="step"]');
  const marker = current.locator('.statedot__ping');
  await expect(marker).toHaveCSS('animation-name', 'statedot-ping');
  await expect(marker).toBeVisible();
  const sprite = preparation.locator('.agent-mascot__sprite > img:last-child');
  await expect(sprite).toBeVisible();
  await expect(page.locator('.agent-mascot__sprite')).toHaveCount(1);
  const firstFrame = await sprite.getAttribute('style');
  await page.clock.runFor(450);
  await expect(sprite).not.toHaveAttribute('style', firstFrame!);
  await page.clock.runFor(4000);
  await expect(sprite).toBeVisible();
  await expect(page.locator('.agent-mascot__sprite')).toHaveCount(1);
  const laterFrame = await sprite.getAttribute('style');
  await page.clock.runFor(450);
  await expect(sprite).not.toHaveAttribute('style', laterFrame!);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect(preparation.locator('.agent-mascot__sprite')).toHaveCount(0);
  await expect(preparation.locator('.agent-mascot__poster')).toBeVisible();
  await page.clock.runFor(1500);
  await expect(preparation.locator('.agent-mascot__sprite')).toHaveCount(0);
  await expect(marker).toHaveCSS('animation-name', 'none');
  await expect(marker).toBeHidden();
  await expect(current.getByText('In progress')).toBeVisible();
  expect(local.creates).toHaveLength(1);
  expect(local.boundary.writes).toEqual([]);
});

test('LOCAL shared desktop setup advances with reduced motion through the first reply', async ({
  page,
  baseURL,
}, info) => {
  const local = await preparationFixture(page, baseURL!);
  local.boundary.agent = { ...local.boundary.agent, desktop: true };
  const reply = 'Shared desktop setup is complete.';
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await page.goto('/agent-manager');
  await page.getByRole('button', { name: /^Cloud computer/ }).click();
  const sharedDesktop = page.getByRole('menuitemcheckbox', { name: 'Shared desktop' });
  await sharedDesktop.click();
  await expect(sharedDesktop).toBeChecked();
  await page.keyboard.press('Escape');
  await page.getByLabel('Your task', { exact: true }).fill(original);
  await page.getByRole('button', { name: 'Start task', exact: true }).click();

  const preparation = page.getByRole('region', { name: 'Task preparation', exact: true });
  const setupDetails = preparation.getByText('Setup details', { exact: true });
  await setupDetails.click();
  const steps = preparation.getByRole('list', { name: 'Agent setup steps' });
  const current = steps.locator('[aria-current="step"]');
  const marker = current.locator('.statedot__ping');
  await expect(current).toContainText('Sandbox');
  await expect(marker).toHaveCSS('animation-name', 'statedot-ping');
  await expect(steps.getByText('Desktop preparation', { exact: true })).toHaveCount(0);
  expect(local.creates).toHaveLength(1);
  expect(JSON.parse(local.creates[0]!.body)).toMatchObject({
    initial_message: original,
    machine_included: true,
  });
  expect(local.creates[0]!.key).toBeTruthy();

  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect(marker).toHaveCSS('animation-name', 'none');
  await expect(marker).toBeHidden();
  await expect(preparation.locator('.agent-mascot__poster')).toBeVisible();
  const elapsed = preparation.getByText(/^Setup elapsed:/);
  const before = await elapsed.textContent();

  const phases = [
    ['sandbox_ready', 'Sandbox'],
    ['key_scope_ready', 'Service access'],
    ['workspace_runtime', 'Workspace'],
    ['agent_startup', 'Agent startup'],
    ['desktop_preparation', 'Desktop preparation'],
  ] as const;
  for (let index = 1; index < phases.length; index++) {
    const [previousPhase, previousLabel] = phases[index - 1]!;
    const [phase, label] = phases[index]!;
    const occurredAt = new Date(await page.evaluate(() => Date.now())).toISOString();
    if (previousPhase !== 'agent_startup') local.report(previousPhase, 'ready', occurredAt);
    local.report(phase, 'running', occurredAt);
    if (phase === 'desktop_preparation') local.bind();
    await page.clock.runFor(1_500);
    if (phase === 'desktop_preparation') {
      await expect(page).toHaveURL(new RegExp(`/agents/${local.boundary.agent.id}$`));
      await expect(preparation.getByRole('textbox', { name: 'Follow-up message' })).toBeVisible();
      await setupDetails.click();
    }
    await expect(current).toContainText(label);
    await expect(current).toContainText('In progress');
    await expect(marker).toHaveCSS('animation-name', 'none');
    if (previousPhase !== 'agent_startup')
      await expect(steps.getByRole('listitem').filter({ hasText: previousLabel })).toContainText(
        'Ready',
      );
  }
  await expect(page).toHaveURL(new RegExp(`/agents/${local.boundary.agent.id}$`));
  await expect(elapsed).not.toHaveText(before!);
  await expect(preparation.locator('.agent-mascot__sprite')).toHaveCount(0);
  await expect(page.getByText(reply, { exact: true })).toHaveCount(0);
  await page.screenshot({ path: info.outputPath('shared-desktop-preparing-reduced-motion.png') });

  const finishedAt = new Date(await page.evaluate(() => Date.now())).toISOString();
  await page.route(`**/api/v1/agents/${local.boundary.agent.id}/transcript`, (route) =>
    route.fulfill({
      json: {
        agent_id: local.boundary.agent.id,
        through_seq: 4,
        turns: [
          {
            turn_sequence: 1,
            started_at: progressAt,
            owner_message: original,
            agent_messages: [reply],
            messages: [
              { sequence: 2, role: 'user', content: original, appended_at: progressAt },
              { sequence: 3, role: 'assistant', content: reply, appended_at: finishedAt },
            ],
            outcome: { type: 'completed', at: finishedAt },
          },
        ],
      },
    }),
  );
  local.report('desktop_preparation', 'ready', finishedAt);
  local.report('agent_startup', 'ready', finishedAt);
  local.complete();
  await page.clock.runFor(3_000);
  await expect(preparation).toHaveCount(0);
  await expect(page.getByText(reply, { exact: true })).toBeVisible();
  await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEnabled();
  await page.screenshot({ path: info.outputPath('shared-desktop-first-reply.png') });
  expect(local.creates).toHaveLength(1);
  expect(local.boundary.writes).toEqual([]);
  expect(local.boundary.errors).toEqual([]);
  expect(local.boundary.unexpected).toEqual([]);
});

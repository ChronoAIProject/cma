import { expect, test, type Locator } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

const phases = [
  'Running a tool',
  'Waiting for more activity',
  'No new activity seen here for 12m',
  'Activity status is unconfirmed',
  'Working',
  'Stopping…',
];

async function phasePositions(toggle: Locator) {
  return toggle.evaluate((button, labels) => {
    const status = button.parentElement?.querySelector('[role=status]');
    if (!status) throw new Error('Missing activity status');
    const prior = status.textContent;
    const positions = labels.map((label) => {
      status.textContent = label;
      const { x, y } = button.getBoundingClientRect();
      const row = button.parentElement!;
      return { x, y, overflow: row.scrollWidth - row.clientWidth };
    });
    status.textContent = prior;
    return positions;
  }, phases);
}

for (const [width, height] of [
  [1440, 900],
  [390, 844],
  [320, 568],
] as const) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL quiet activity and keyboard focus at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      fixture.queued.enabled = true;
      fixture.streamKeepAliveMs = 250;
      fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      fixture.append({ type: 'message', role: 'user', content: 'Check the example.' });
      try {
        await page.setViewportSize({ width, height });
        await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: theme });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        await fixture.route(page, baseURL!);
        await page.goto('/agents/agt_contract');
        await expect.poll(() => fixture.streams.size).toBe(1);
        const entry = page.getByRole('button', { name: 'View activity', exact: true });
        const composer = page.getByRole('textbox', { name: 'Message', exact: true });
        const progress = page.getByText('The first check is ready.');
        for (let index = 0; index < 5; index++) {
          const id = `step-${index}`;
          fixture.append({
            type: 'tool_started',
            call_id: id,
            title: `example command ${index}`,
            kind: 'execute',
            status: 'running',
          });
          if (index < 4) {
            fixture.append({
              type: 'tool_updated',
              call_id: id,
              title: null,
              status: index === 0 ? 'failed' : 'completed',
              output: { text: `Example output ${index}`, truncated: false },
            });
          }
          if (index === 2)
            fixture.append({
              type: 'message',
              role: 'assistant',
              content: 'The first check is ready.',
            });
        }
        await expect(progress).toBeInViewport({ ratio: 1 });
        await expect(page.getByLabel('Latest recorded output')).toHaveCount(0);
        await expect(page.getByLabel('Recorded output')).toHaveCount(0);
        await expect(page.getByText('example command 0', { exact: true })).toHaveCount(0);
        await expect(page.locator('[data-tone="active"] time')).toBeVisible();
        const [first, ...rest] = await phasePositions(entry);
        expect(first?.overflow).toBe(0);
        for (const position of rest) expect(position).toEqual(first);
        const editor = await composer.boundingBox();
        const reply = await progress.boundingBox();
        await page.screenshot({ path: info.outputPath('conversation.png') });

        await entry.press('Enter');
        const dialog = page.getByRole('dialog', { name: 'Activity' });
        const close = dialog.getByRole('button', { name: 'Close' });
        const steps = dialog.getByRole('button', { name: /^Command \d/ });
        await expect(close).toBeFocused();
        await expect(steps).toHaveCount(5);
        await expect(dialog.getByText('Elapsed', { exact: true })).toBeHidden();
        await expect(dialog.locator('pre')).toHaveCount(0);
        expect((await steps.first().boundingBox())?.height).toBe(48);
        if (width < 500) {
          expect((await close.boundingBox())?.height).toBe(44);
          expect((await dialog.boundingBox())?.x).toBe(16);
        } else {
          expect((await dialog.boundingBox())?.width).toBe(560);
        }
        const panel = await dialog.boundingBox();
        await page.screenshot({ path: info.outputPath('activity.png') });
        await page.keyboard.press('Tab');
        await expect(dialog.getByRole('region', { name: 'Activity details' })).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(steps.first()).toBeFocused();
        await expect(steps.first()).toContainText('Failed');
        await page.keyboard.press('Enter');
        await expect(dialog.getByLabel('Recorded output')).toHaveText('Example output 0');
        expect(await dialog.boundingBox()).toEqual(panel);
        expect(await composer.boundingBox()).toEqual(editor);
        expect(await progress.boundingBox()).toEqual(reply);
        await expect
          .poll(() => dialog.evaluate((node) => node.scrollWidth - node.clientWidth))
          .toBe(0);
        await page.screenshot({ path: info.outputPath('detail.png') });
        await page.keyboard.press('Tab');
        await expect(dialog.getByRole('button', { name: 'View in Operations' })).toBeFocused();
        for (let index = 1; index < 5; index++) {
          await page.keyboard.press('Tab');
          await expect(steps.nth(index)).toBeFocused();
        }
        await expect(steps.last()).toBeInViewport({ ratio: 1 });
        await page.keyboard.press('Escape');
        await expect(dialog).toHaveCount(0);
        await expect(entry).toBeFocused();

        fixture.append({ type: 'turn_completed', turn_sequence: 1 });
        await expect(
          page.getByRole('region', { name: 'What the agent is working through' }),
        ).toHaveCount(0);
        await expect(entry).toHaveCount(1);
        await expect(entry).toBeFocused();
        await expect(entry).toHaveAttribute('aria-expanded', 'false');
        expect(fixture.errors).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
        expect(fixture.writes).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}

test('LOCAL quiet activity mounts output on demand after 2,500 events and 300 commands', async ({
  page,
  baseURL,
}, info) => {
  const fixture = new LocalAgentV2();
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.streamKeepAliveMs = 15_000;
  const output = 'Recorded example output '.repeat(85);
  try {
    await fixture.route(page, baseURL!);
    await page.goto('/agents/agt_contract');
    await expect.poll(() => fixture.streams.size).toBe(1);
    for (let index = 0; index < 300; index++) {
      fixture.append({
        type: 'tool_started',
        call_id: `command-${index}`,
        kind: 'execute',
        title: `example long command ${index}`,
        status: 'running',
      });
    }
    for (let index = 0; index < 2198; index++) {
      fixture.append({
        type: 'tool_updated',
        call_id: `command-${index % 300}`,
        title: null,
        status: 'completed',
        output: { text: output + index, truncated: false },
      });
    }
    fixture.append({
      type: 'message',
      role: 'assistant',
      content: 'All recorded steps are available.',
    });
    await expect(page.getByText('All recorded steps are available.')).toBeVisible({
      timeout: 20_000,
    });
    const entry = page.getByRole('button', { name: 'View activity' });
    const dialog = page.getByRole('dialog', { name: 'Activity' });
    await entry.evaluate((button) => {
      button.addEventListener('click', () => performance.mark('activity-pressed'), {
        once: true,
        capture: true,
      });
    });
    await entry.click();
    await expect(dialog.getByRole('button', { name: /^Command \d/ })).toHaveCount(300);
    const openMs = await dialog.evaluate(
      () => performance.measure('activity-open', 'activity-pressed').duration,
    );
    await info.attach('activity-open-ms', {
      body: String(Math.round(openMs)),
      contentType: 'text/plain',
    });
    expect(openMs).toBeLessThan(1000);
    await expect(dialog.locator('pre')).toHaveCount(0);
    await dialog.getByRole('button', { name: /^Command 300\b/ }).click();
    await expect(dialog.getByLabel('Recorded output')).toHaveText(output + '2099');
    await expect(dialog.getByLabel('Recorded output')).toHaveCount(1);
    expect(fixture.items).toHaveLength(2500);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

for (const outcome of ['approval', 'failure'] as const) {
  test(`LOCAL activity announces a turn ${outcome} and returns to its details`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.streamKeepAliveMs = 250;
    const title = outcome === 'approval' ? 'Publish the sample preview?' : 'Turn timed out';
    try {
      await page.setViewportSize({ width: 390, height: 844 });
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      await expect.poll(() => fixture.streams.size).toBe(1);
      await page.getByRole('button', { name: 'View activity' }).press('Enter');
      const dialog = page.getByRole('dialog', { name: 'Activity' });
      await expect(dialog).toBeVisible();
      fixture.append(
        outcome === 'approval'
          ? {
              type: 'approval_requested',
              approval_id: 'preview',
              action: title,
              detail: 'Make the sample preview available to reviewers.',
            }
          : {
              type: 'turn_failed',
              turn_sequence: 1,
              failure: { class: 'agent_turn_timeout', detail: 'Synthetic timeout' },
            },
      );
      await expect(dialog.getByRole('alert')).toHaveText(
        outcome === 'approval' ? 'Approval needed' : 'Agent run failed',
      );
      await expect(dialog.getByText('Waiting for more activity', { exact: true })).toHaveCount(0);
      await page.screenshot({ path: info.outputPath(`${outcome}-in-activity.png`) });
      await expect(dialog.getByRole('button', { name: 'Close' })).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(dialog.getByRole('button', { name: 'Review', exact: true })).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(dialog).toHaveCount(0);
      await expect(page.getByRole('heading', { name: title, exact: true })).toBeFocused();
      if (outcome === 'approval')
        await expect(page.getByRole('button', { name: 'Allow' })).toBeEnabled();
    } finally {
      await fixture.close(page);
    }
  });
}

test('LOCAL Activity keeps focus and command details when resized across 320px', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.streamKeepAliveMs = 250;
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.append({
    type: 'tool_started',
    call_id: 'example',
    title: 'Check the sample',
    kind: 'execute',
    status: 'running',
  });
  try {
    await page.setViewportSize({ width: 195, height: 422 });
    await fixture.route(page, baseURL!);
    await page.goto('/agents/agt_contract');
    await expect.poll(() => fixture.streams.size).toBe(1);
    await page.getByRole('button', { name: 'View activity' }).press('Enter');
    const dialog = page.getByRole('dialog', { name: 'Activity' });
    const close = dialog.getByRole('button', { name: 'Close', exact: true });
    const row = dialog.getByRole('button', { name: /^Command 1\b/ });
    await expect(row).toBeInViewport({ ratio: 1 });
    const before = { close: await close.boundingBox(), row: await row.boundingBox() };
    fixture.append({
      type: 'approval_requested',
      approval_id: 'sample',
      action: 'Review sample?',
      detail: 'Publish the sample.',
    });
    const alert = dialog.getByRole('alert');
    const review = dialog.getByRole('button', { name: 'Review', exact: true });
    await expect(alert).toHaveText('Approval needed');
    await expect(alert).toBeInViewport({ ratio: 1 });
    await expect(review).toBeInViewport({ ratio: 1 });
    const [alertBox, reviewBox] = await Promise.all([alert.boundingBox(), review.boundingBox()]);
    expect(alertBox!.y).toBeGreaterThan(before.close!.y + before.close!.height);
    expect(alertBox!.x + alertBox!.width).toBeLessThan(reviewBox!.x);
    expect(alertBox!.y + alertBox!.height).toBeLessThanOrEqual(before.row!.y);
    expect(reviewBox!.height).toBe(44);
    expect(await close.boundingBox()).toEqual(before.close);
    expect(await row.boundingBox()).toEqual(before.row);

    await row.press('Enter');
    await expect(row).toBeFocused();
    await expect(row).toHaveAttribute('aria-expanded', 'true');
    const openedDialog = await dialog.elementHandle();
    for (const [width, height, headerHeight] of [
      [390, 844, 61],
      [195, 422, 121],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect
        .poll(() =>
          dialog.evaluate((panel) => {
            const body = panel.querySelector('.modal__body')!;
            return body.getBoundingClientRect().top - panel.getBoundingClientRect().top;
          }),
        )
        .toBe(headerHeight);
      expect(await dialog.evaluate((panel, opened) => panel === opened, openedDialog)).toBe(true);
      await expect(alert).toBeInViewport({ ratio: 1 });
      await expect(review).toBeInViewport({ ratio: 1 });
      await expect(row).toBeFocused();
      await expect(row).toHaveAttribute('aria-expanded', 'true');
    }
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL activity keyboard scrolling and return to the composer preserve transcript position', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.streamKeepAliveMs = 250;
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  try {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await fixture.route(page, baseURL!);
    await page.goto('/agents/agt_contract');
    await expect.poll(() => fixture.streams.size).toBe(1);
    fixture.append({
      type: 'tool_started',
      call_id: 'example',
      title: 'Check the sample',
      kind: 'execute',
      status: 'running',
    });
    fixture.append({
      type: 'message',
      role: 'assistant',
      content: Array.from({ length: 70 }, (_, i) => `Recorded observation ${i + 1}.`).join('\n\n'),
    });
    fixture.live(
      'reasoning_summary_delta',
      Array.from({ length: 80 }, (_, i) => `Reviewing example ${i + 1}.`).join('\n'),
    );
    await expect(page.getByText('Recorded observation 70.', { exact: true })).toBeVisible();
    const transcript = page.locator('.agent-surface__conversation');
    await expect
      .poll(() => transcript.evaluate((element) => element.scrollTop))
      .toBeGreaterThan(1000);
    await page.getByRole('button', { name: 'View activity' }).press('Enter');
    const dialog = page.getByRole('dialog', { name: 'Activity' });
    await expect(dialog.getByRole('button', { name: 'Close' })).toBeFocused();
    const body = dialog.getByRole('region', { name: 'Activity details' });
    await expect(body.getByText(/Reviewing example 80/)).toBeVisible();
    await page.keyboard.press('Tab');
    await expect(body).toBeFocused();
    await page.keyboard.press('PageDown');
    await expect.poll(() => body.evaluate((element) => element.scrollTop)).toBeGreaterThan(0);
    fixture.append({ type: 'turn_completed', turn_sequence: 1 });
    await expect(page.locator('.active-thinking')).toHaveCount(0);
    const top = await transcript.evaluate((element) => element.scrollTop);
    expect(top).toBeGreaterThan(1000);
    await page.keyboard.press('Escape');
    await expect(page.getByRole('textbox', { name: 'Message' })).toBeFocused();
    expect(await transcript.evaluate((element) => element.scrollTop)).toBe(top);
  } finally {
    await fixture.close(page);
  }
});

for (const mode of ['entry', 'dialog', 'moved'] as const) {
  test(`LOCAL completion without steps respects focus from ${mode} with motion enabled`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    fixture.streamKeepAliveMs = 250;
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    try {
      await page.emulateMedia({ reducedMotion: 'no-preference' });
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      await expect.poll(() => fixture.streams.size).toBe(1);
      const entry = page.getByRole('button', { name: 'View activity', exact: true });
      const dialog = page.getByRole('dialog', { name: 'Activity' });
      const composer = page.getByRole('textbox', { name: 'Message', exact: true });
      const otherControl = page.getByRole('button', { name: 'More Agent actions', exact: true });
      if (mode === 'dialog') {
        await entry.press('Enter');
        await expect(dialog.getByRole('button', { name: 'Close', exact: true })).toBeFocused();
      } else {
        await entry.focus();
        if (mode === 'moved') {
          await otherControl.focus();
          await expect(otherControl).toBeFocused();
        }
      }
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      await expect(page.locator('.active-thinking')).toHaveCount(0);
      await expect(dialog).toHaveCount(0);
      await expect(mode === 'moved' ? otherControl : composer).toBeFocused();
    } finally {
      await fixture.close(page);
    }
  });
}

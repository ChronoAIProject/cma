import { expect, test } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { LocalAgentV2 } from './agent-v2.fixture';
import { files } from './agent-files-sharing.fixture';

for (const activation of ['click', 'Enter', 'click without native button focus'] as const) {
  test(`LOCAL Computer keeps focus when opened from Details with ${activation}`, async ({
    page,
    baseURL,
    browserName,
  }) => {
    if (browserName === 'chromium') {
      const cdp = await page.context().newCDPSession(page);
      await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
    }
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    await page.setViewportSize({ width: 1600, height: 900 });
    await page.goto(`/agents/${boundary.agent.id}`);

    const details = page.getByRole('complementary', { name: 'Agent details', exact: true });
    const showDetails = page.getByRole('button', { name: 'Show Agent details', exact: true });
    const showComputer = page.getByRole('button', { name: 'Show Agent computer', exact: true });
    const hideComputer = page.getByRole('button', { name: 'Hide Agent computer', exact: true });
    const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });

    await showDetails.press('Enter');
    await expect(details.getByRole('heading', { name: 'Details', exact: true })).toBeFocused();
    if (activation === 'click without native button focus') {
      await showComputer.evaluate((button) => {
        button.addEventListener('mousedown', (event) => event.preventDefault(), { once: true });
      });
    }
    if (activation === 'Enter') await showComputer.press('Enter');
    else await showComputer.click();

    await expect(details).toBeHidden();
    await expect(computer).toBeVisible();
    await expect(hideComputer).toBeFocused();
    await computer.getByRole('button', { name: 'Close computer', exact: true }).press('Enter');
    await expect(showComputer).toBeFocused();

    await showComputer.press('Enter');
    await expect(computer).toBeVisible();
    await expect(hideComputer).toBeFocused();
    expect(boundary.writes).toEqual([]);
  });
}

test('LOCAL shared Desktop switches from Files to Screen and restores focus', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  const filesystem = await files(page, false);
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.route('**/api/v1/agents/agt_contract', (route) =>
    route.fulfill({
      json: {
        access: 'shared',
        id: 'agt_contract',
        title: 'Shared Agent',
        status: 'ready',
        created_at: localTime,
        updated_at: localTime,
      },
    }),
  );
  await page.route('**/api/v1/resource-access/agent/agt_contract', (route) =>
    route.fulfill({
      json: {
        capabilities: ['view_details', 'view_history', 'view_files'],
        policy_revision: 1,
        revalidate_at: null,
        owner: { kind: 'person', is_current_person: false },
      },
    }),
  );
  await page.goto('/agents/agt_contract');
  await expect(page.getByRole('heading', { name: 'Shared Agent', exact: true })).toBeVisible();
  const desktop = page
    .locator('.agent-toolbar')
    .getByRole('button')
    .filter({ hasText: /^Desktop$/ });
  const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
  const screen = computer.getByRole('tab', { name: 'Screen', exact: true });
  const filesTab = computer.getByRole('tab', { name: 'Files', exact: true });
  await page.getByRole('button', { name: 'Show Agent details', exact: true }).press('Enter');
  const details = page.getByRole('complementary', { name: 'Agent details', exact: true });
  await expect(details.getByRole('heading', { name: 'Details', exact: true })).toBeFocused();
  await desktop.press('Enter');
  await expect(details).toBeHidden();
  await expect(desktop).toBeFocused();
  await expect(screen).toHaveAttribute('aria-selected', 'true');
  await filesTab.click();
  await expect(filesTab).toHaveAttribute('aria-selected', 'true');
  await desktop.click();
  await expect(screen).toHaveAttribute('aria-selected', 'true');
  await expect(desktop).toHaveAttribute('aria-expanded', 'true');
  await computer.getByRole('button', { name: 'Close computer', exact: true }).press('Enter');
  await expect(computer).toBeHidden();
  await expect(desktop).toBeFocused();
  expect(filesystem.writes).toEqual([]);
});

test('LOCAL compact Operations returns focus to the invoking command', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const commands = ['First command', 'Second command', 'Third command'] as const;
  fixture.append({ type: 'turn_started', turn_sequence: 1 });
  for (const [index, title] of commands.entries()) {
    const call_id = `command-${index}`;
    fixture.append({
      type: 'tool_started',
      call_id,
      title,
      kind: 'execute',
      status: 'in_progress',
    });
    fixture.append({ type: 'tool_updated', call_id, title: null, status: 'completed' });
  }
  fixture.append({ type: 'turn_completed', turn_sequence: 1 });

  try {
    await fixture.route(page, baseURL!);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto('/agents/agt_contract');
    await page.getByRole('button', { name: /^Ran 3 commands/ }).press('Enter');
    const dialog = page.getByRole('dialog', { name: 'Agent panel' });
    for (const [title, nextTitle] of [
      [commands[0], commands[1]],
      [commands[1], commands[2]],
    ] as const) {
      const tool = page.getByRole('article', { name: `Tool call: ${title}`, exact: true });
      const opener = tool.getByRole('button', { name: 'View in Operations', exact: true });
      await opener.press('Enter');
      await expect(dialog.getByRole('article', { name: `Operation: ${title}` })).toBeFocused();
      await page.keyboard.press('Escape');
      await expect(dialog).toBeHidden();
      await expect(opener).toBeFocused();
      await page.keyboard.press('Tab');
      const next = page.getByRole('article', { name: `Tool call: ${nextTitle}`, exact: true });
      await expect(next.getByRole('button', { name: new RegExp(nextTitle) })).toBeFocused();
    }
    expect(fixture.writes).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

for (const [width, height] of [
  [375, 812],
  [390, 844],
  [1600, 900],
] as const) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Screen and Files return focus at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      boundary.sandbox = { ...boundary.sandbox, status: 'pausing' };
      boundary.agent = {
        ...boundary.agent,
        sandbox: { ...boundary.agent.sandbox, status: 'pausing' },
      };
      await boundary.route(page, baseURL!);
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.goto(`/agents/${boundary.agent.id}`);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const opener = page.getByRole('button', { name: 'Show Agent computer', exact: true });
      const share = page.getByRole('button', { name: 'Share', exact: true });
      const more = page.getByRole('button', { name: 'More Agent actions', exact: true });
      const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
      const screen = computer.getByRole('tab', { name: 'Screen', exact: true });
      const files = computer.getByRole('tab', { name: 'Files', exact: true });

      for (const view of ['Screen', 'Files'] as const) {
        await opener.press('Enter');
        await expect(screen).toHaveAttribute('aria-selected', 'true');
        if (view === 'Files') {
          await screen.press('End');
          await expect(files).toBeFocused();
          await expect(files).toHaveAttribute('aria-selected', 'true');
        }
        await computer
          .getByRole('button', {
            name: view === 'Screen' ? 'Close computer' : 'Close files',
            exact: true,
          })
          .press('Enter');
        await expect(computer).toBeHidden();
        await expect(opener).toBeFocused();
        await expect(opener).toHaveAttribute('aria-expanded', 'false');
        await expect(opener).not.toHaveCSS('box-shadow', 'none');
        await expect(opener).toBeInViewport();
        await page.screenshot({
          path: info.outputPath(`focus-after-${view.toLowerCase()}-close.png`),
        });
        await page.keyboard.press('Tab');
        await expect(share).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(more).toBeFocused();
        await page.keyboard.press('Shift+Tab');
        await expect(share).toBeFocused();
        await page.keyboard.press('Shift+Tab');
        await expect(opener).toBeFocused();
      }
      await page.keyboard.press('Enter');
      await expect(screen).toHaveAttribute('aria-selected', 'true');
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}

import { test, expect, type Locator } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import './agent-settings-permission.cases';
import { LocalAgentV2, binding } from './agent-v2.fixture';
import { LocalSandboxFilters } from './sandbox-status-filter.fixture';
import { insideViewport, rail, routeHead, routePolicy, settleShell } from './shell-layout.fixture';
import { registerNavigationFocusCases } from './shell-navigation-focus.cases';
import { registerNewAgentAccessibilityCases } from './shell-new-agent-a11y.cases';
import './shell-skip-navigation.cases';
import './agent-status-copy.cases';

registerNavigationFocusCases();
registerNewAgentAccessibilityCases();
for (const width of [390, 360, 320]) {
  for (const running of [false, true]) {
    test(`LOCAL cold ${width}px shell keeps ${running ? 'active' : 'idle'} conversation controls usable`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      if (running) {
        fixture.queued.enabled = true;
        fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      }
      try {
        await page.setViewportSize({ width, height: 844 });
        await fixture.route(page, baseURL!);
        await routeHead(page, fixture);
        await page.route('**/api/v2/agents/agt_contract/queued-inputs', (route) =>
          route.fulfill({
            json: {
              object: 'cma.agent.queued_inputs',
              agent_id: 'agt_contract',
              data: [],
              next_after: null,
            },
          }),
        );
        await page.route('**/api/v1/agents/agt_contract/models', (route) =>
          route.fulfill({ json: { models: [{ id: 'gpt-6', label: 'GPT-6', available: true }] } }),
        );
        await page.goto('/agents/agt_contract');
        const field = page.getByRole('textbox', { name: 'Message', exact: true });
        const send = page.getByRole('button', {
          name: running ? 'Queue message' : 'Send message',
          exact: true,
        });
        const attach = page.getByRole('button', { name: 'Attach files', exact: true });
        const stop = page.getByRole('button', { name: 'Stop response', exact: true });
        await expect(field).toBeEnabled();
        await settleShell(page, width, rail(width));
        await page.evaluate(() => document.fonts.ready.then(() => undefined));
        if (running) {
          const progress = page.getByRole('region', { name: 'What the agent is working through' });
          await expect(progress).toBeVisible();
          await expect(progress.locator('.agent-mascot__artwork')).toHaveCount(0);
          const activity = page.getByRole('region', { name: 'Agent activity' });
          await expect(activity).toHaveCount(0);
          await expect(send).toHaveCount(0);
          await expect(stop).toBeEnabled();
          await insideViewport(stop);
          expect((await stop.boundingBox())!.width).toBeGreaterThanOrEqual(44);
          expect((await stop.boundingBox())!.height).toBeGreaterThanOrEqual(44);
        }
        const stopBox = running ? await stop.boundingBox() : null;
        await field.fill('Keep this draft while resizing the full shell.');
        await expect(send).toBeEnabled();
        await expect(stop).toHaveCount(0);
        // Steering is offered only while a turn runs.
        const steering = page.getByRole('button', { name: /^Steering mode/ });
        await expect(steering).toHaveCount(running ? 1 : 0);
        for (const element of running ? [field, send, attach, steering] : [field, send, attach]) {
          await insideViewport(element);
        }
        expect((await field.boundingBox())!.width).toBeGreaterThanOrEqual(140);
        for (const button of [send, attach]) {
          const minWidth = button === attach && running && width <= 352 ? 36 : 44;
          expect((await button.boundingBox())!.width).toBeGreaterThanOrEqual(minWidth);
          expect((await button.boundingBox())!.height).toBeGreaterThanOrEqual(44);
        }
        if (running) {
          expect(await send.boundingBox()).toEqual(stopBox);
        }
        const form = page.getByRole('form', { name: 'Message Agent' });
        const box = (await page.locator('.agent-composer__box').boundingBox())!;
        const context = form.getByRole('button', { name: /^Context usage:/ });
        await expect(context).toHaveAccessibleDescription(/Context.*0.*limit not reported/i);
        await expect(context).toHaveAccessibleDescription(
          /Agent total.*0 tokens · 0 input · 0 output · Cache split unknown/,
        );
        for (const control of [
          form.getByRole('button', { name: /^Model and reasoning effort:/ }),
          form.getByRole('button', { name: 'Permission mode', exact: true }),
          context,
        ]) {
          await insideViewport(control);
          const bounds = (await control.boundingBox())!;
          expect(bounds.y).toBeGreaterThanOrEqual(box.y);
          expect(bounds.y + bounds.height).toBeLessThanOrEqual(box.y + box.height);
          expect(bounds.height).toBeGreaterThanOrEqual(44);
        }
        await page.getByRole('button', { name: 'Show Agent files', exact: true }).click();
        const closeFiles = page.getByRole('button', { name: 'Close computer', exact: true });
        await expect(closeFiles).toBeVisible();
        await closeFiles.click();
        await expect(field).toHaveValue('Keep this draft while resizing the full shell.');
        await settleShell(page, width, rail(width));
        await insideViewport(field);
        await page.screenshot({
          path: info.outputPath(`cold-${width}-${running ? 'active' : 'idle'}.png`),
        });
        expect(fixture.writes).toEqual([]);
        expect(fixture.boundary.writes).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
        expect(fixture.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}

test('LOCAL expanded navigation fits its rail and still scrolls vertically', async ({
  page,
  baseURL,
}) => {
  await page.setViewportSize({ width: 1440, height: 640 });
  const fixture = new LocalSandboxFilters();
  const { boundary } = fixture;
  const task = boundary.workspace.agents[0]!;
  const taskTitle = 'Task '.repeat(30).trim();
  const sandboxName = 'Sandbox '.repeat(25).trim();
  boundary.workspace = {
    ...boundary.workspace,
    agents: [
      task,
      ...Array.from({ length: 24 }, (_, index) => ({
        ...task,
        id: `agt_rail_${index}`,
        worktree_id: `wkt_rail_${index}`,
        title: `${taskTitle} ${index}`,
      })),
    ],
  };
  fixture.sandboxes.push(
    ...Array.from({ length: 24 }, (_, index) => ({
      ...fixture.sandboxes[0]!,
      id: `sbx_rail_${index}`,
      name: `${sandboxName} ${index}`,
      status: 'active' as const,
    })),
  );
  await fixture.route(page, baseURL!);
  await routePolicy(page);
  await page.route(
    /\/api\/v1\/(?:build-info|agents\/agt_rail_\d+(?:\/(?:channel-usage|provenance))?)$/,
    (route) => route.fulfill({ status: 404, json: { code: 'not_found' } }),
  );
  await page.goto('/agents/agt_contract');
  const account = page.getByRole('button', { name: /account menu/i });
  await account.click();
  await page
    .getByRole('group', { name: 'Appearance' })
    .getByRole('menuitemradio', { name: 'Light', exact: true })
    .click();
  await page
    .getByRole('group', { name: 'System text size' })
    .getByRole('menuitemradio', { name: 'Medium', exact: true })
    .click();
  await page.keyboard.press('Escape');
  const list = page.locator('.manager-navigation__list');
  const navigation = page.locator('.sidebar__navigation');
  const expectRailFits = async (scrollArea: Locator) => {
    await expect
      .poll(() => scrollArea.evaluate((node) => node.scrollWidth - node.clientWidth))
      .toBe(0);
    expect(
      await scrollArea.evaluate((node) => {
        node.scrollTop = 80;
        const position = node.scrollTop;
        node.scrollTop = 0;
        return position;
      }),
    ).toBeGreaterThan(0);
  };
  const expectTruncation = async (id: string) => {
    const label = list.locator(`[data-node-id="${id}"] .tree-row__name`);
    await expect(label).toBeVisible();
    await expect(label).toHaveCSS('text-overflow', 'ellipsis');
    expect(await label.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeGreaterThan(0);
  };
  const mode = page.getByRole('group', { name: 'Navigation view' });
  const tasks = mode.getByRole('button', { name: 'Tasks', exact: true });
  const environments = mode.getByRole('button', { name: 'Environments', exact: true });
  await expect(tasks).toHaveAttribute('aria-pressed', 'true');
  const current = list.locator('[data-node-id="agent:agt_contract"][aria-selected="true"]');
  await expect(current).toHaveCSS('height', '48px');
  await expect(current.locator('.tree-row__name')).toHaveCSS('font-weight', '600');
  expect(
    await current.evaluate((row) => getComputedStyle(row, '::before').borderInlineStartWidth),
  ).toBe('2px');
  await expectTruncation('agent:agt_rail_0');
  await expectRailFits(list);
  await environments.click();
  const idle = page.getByRole('region', { name: 'Idle · No tasks sandboxes' });
  const expand = idle.getByRole('button', { name: 'Expand Idle · No tasks sandboxes' });
  await expand.click();
  const collapse = idle.getByRole('button', { name: 'Collapse Idle · No tasks sandboxes' });
  await expect(collapse).toBeVisible();
  await expectTruncation('sandbox:sbx_rail_0');
  await expectRailFits(navigation);
  await collapse.click();
  await expect(idle.getByRole('tree')).toHaveCount(0);
  await expectRailFits(navigation);
  await tasks.click();
  await expectRailFits(list);
  await environments.click();
  await expand.click();
  await expect(idle.getByRole('tree')).toBeVisible();
  await expectRailFits(navigation);
  expect(fixture.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

test('LOCAL long task titles leave room for sidebar state and elapsed time', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalSandboxFilters();
  const { boundary } = fixture;
  const task = boundary.workspace.agents[0]!;
  const longTitle = 'A long synthetic task title '.repeat(5);
  boundary.workspace = {
    ...boundary.workspace,
    agents: [
      { ...task, id: 'agt_ready', title: `${longTitle} ready`, task_status: 'not_started' },
      {
        ...task,
        id: 'agt_running',
        title: `${longTitle} running`,
        status: 'working',
        task_started_at: new Date().toISOString(),
      },
    ],
  };
  await fixture.route(page, baseURL!);
  await routePolicy(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/');
  const tree = page.getByRole('tree', { name: 'Personal Agents' });
  for (const width of [1440, 390, 320]) {
    if (width !== 1440) {
      await page.setViewportSize({ width, height: 844 });
      await settleShell(page, width, 0);
      await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
    }
    const ready = tree.getByRole('treeitem', { name: /Ready to start/ });
    const running = tree.getByRole('treeitem', { name: /Working/ });
    for (const row of [ready, running]) {
      await expect(row).toBeInViewport();
      const title = row.locator('.tree-row__name');
      await expect(title).toHaveCSS('text-overflow', 'ellipsis');
      expect(await title.evaluate((node) => node.clientWidth)).toBeGreaterThan(0);
      expect(await title.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeGreaterThan(
        0,
      );
    }
    await expect(ready.locator('.task-ready')).toHaveText('Ready to start');
    await expect(running.locator('.task-running')).not.toBeEmpty();
    for (const row of [ready, running]) {
      await expect
        .poll(() =>
          row.locator('.tree-row__meta').evaluate((meta) => {
            const box = meta.getBoundingClientRect();
            return (
              meta.scrollWidth === meta.clientWidth &&
              Array.from(meta.children).every(
                (child) =>
                  child.getBoundingClientRect().right <= box.right + 0.5 &&
                  child.scrollWidth === child.clientWidth,
              )
            );
          }),
        )
        .toBe(true);
    }
    if (width !== 1440)
      await page.getByRole('button', { name: 'Hide navigation', exact: true }).click();
  }
});

test('LOCAL shell resize preserves draft, desktop navigation width and manual collapse', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  await routePolicy(page);
  await page.setViewportSize({ width: 1440, height: 844 });
  await page.goto('/agents/agt_contract');
  const input = page.getByRole('textbox', { name: 'Message', exact: true });
  await expect(input).toBeEnabled();
  await expect(page.getByRole('button', { name: 'Show Agent files', exact: true })).toBeVisible();
  await expect(page.getByRole('complementary', { name: 'Agent computer' })).toBeHidden();
  await input.fill('Keep this draft while resizing the full shell.');
  await settleShell(page, 1440, 272);
  const handle = (await page.getByRole('separator', { name: 'Resize navigation' }).boundingBox())!;
  const startX = handle.x + handle.width / 2;
  await page.mouse.move(startX, handle.y + 40);
  await page.mouse.down();
  await page.mouse.move(startX + 48, handle.y + 40, { steps: 4 });
  await page.mouse.up();
  await settleShell(page, 1440, 320);
  for (const width of [390, 320, 1440]) {
    await page.setViewportSize({ width, height: 844 });
    await settleShell(page, width, width < 1024 ? rail(width) : 320);
    await insideViewport(input);
    await expect(input).toHaveValue('Keep this draft while resizing the full shell.');
  }
  await page.getByRole('button', { name: 'Hide navigation', exact: true }).click();
  await settleShell(page, 1440, 56);
  for (const width of [320, 1440]) {
    await page.setViewportSize({ width, height: 844 });
    await settleShell(page, width, rail(width));
    await expect(input).toHaveValue('Keep this draft while resizing the full shell.');
  }
  await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
  await settleShell(page, 1440, 320);
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

for (const authenticated of [false, true]) {
  test(`LOCAL landing preserves ${authenticated ? 'signed in task navigation' : 'signed out landing without application navigation'}`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    await routePolicy(page);
    if (!authenticated)
      await page.route('**/auth/session', (route) =>
        route.fulfill({ json: { authenticated: false } }),
      );
    await page.goto('/');
    if (authenticated) {
      await expect(
        page.getByRole('heading', { name: /^Good (morning|afternoon|evening)\.$/ }),
      ).toBeVisible();
      const newAgent = page
        .getByRole('complementary', { name: 'Application navigation' })
        .getByRole('button', { name: 'New agent', exact: true });
      await expect(newAgent).not.toHaveAttribute('aria-current');
      await expect(newAgent).toHaveClass(/\bsidebar__new--active\b/);
      await page.getByLabel('Your task').fill('Retain this Home draft across screen sizes.');
      await page.getByRole('button', { name: 'Hide navigation', exact: true }).click();
    } else await expect(page.getByRole('button', { name: 'Get Started' })).toBeVisible();
    for (const width of [1440, 800, 320]) {
      await page.setViewportSize({ width, height: 900 });
      if (authenticated) await settleShell(page, width, rail(width));
      else await expect(page.locator('.frame')).toHaveCount(0);
      if (authenticated) {
        await expect(page.getByLabel('Your task')).toHaveValue(
          'Retain this Home draft across screen sizes.',
        );
        await expect(
          page.getByRole('button', { name: 'Show navigation', exact: true }),
        ).toBeVisible();
      } else
        await expect(page.getByRole('button', { name: /(?:Show|Hide) navigation/ })).toHaveCount(0);
      await expect(page.getByRole('separator', { name: 'Resize navigation' })).toHaveCount(
        authenticated && width >= 640 ? 1 : 0,
      );
      await expect(page.locator('.frame[data-sidebar-overlay]')).toHaveCount(0);
    }
    if (authenticated) {
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
      await expect(
        page.getByRole('button', { name: 'Hide navigation', exact: true }),
      ).toBeVisible();
      await page.getByRole('link', { name: 'CMA home' }).click();
      await expect(
        page.getByRole('heading', { name: /^Good (morning|afternoon|evening)\.$/ }),
      ).toBeVisible();
      await expect(page.getByLabel('Your task')).toHaveValue(
        'Retain this Home draft across screen sizes.',
      );
    }
    expect(boundary.writes).toEqual([]);
  });
}

test('LOCAL New agent fills the navigation and becomes an icon when it collapses', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  await routePolicy(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/');
  const newAgent = page
    .getByRole('complementary', { name: 'Application navigation' })
    .getByRole('button', { name: 'New agent', exact: true });
  const shape = () =>
    newAgent.evaluate((node) => {
      const { width, height } = node.getBoundingClientRect();
      const { justifyContent } = getComputedStyle(node);
      return { fills: width === node.parentElement!.clientWidth, width, height, justifyContent };
    });

  await settleShell(page, 1440, 272);
  const open = await shape();
  expect(open).toMatchObject({ fills: true, height: 36, justifyContent: 'flex-start' });
  expect(open.width).toBeGreaterThan(200);

  await page.getByRole('button', { name: 'Hide navigation', exact: true }).click();
  await settleShell(page, 1440, rail(1440));
  const collapsed = await shape();
  expect(collapsed).toMatchObject({ fills: true, height: 36, justifyContent: 'center' });
  // The navigation asks for its whole width, which wins over the 36px square of the control.
  expect(collapsed.width).toBeGreaterThan(36);
  expect(boundary.writes).toEqual([]);
});

test('LOCAL system text scales user and Agent content together without changing message geometry', async ({
  page,
  baseURL,
}, info) => {
  const fixture = new LocalAgentV2();
  fixture.append({ type: 'turn_started', turn_sequence: 1 });
  fixture.append({ type: 'message', role: 'user', content: 'Review this example.' });
  fixture.append({
    type: 'message',
    role: 'assistant',
    content:
      '# Example\n\nReadable explanation with `inline code`.\n\n```text\nconst value = 42;\n```\n\n- A useful list item\n\n| Name | Value |\n| --- | --- |\n| example | 42 |',
  });
  fixture.append({ type: 'turn_completed', turn_sequence: 1 });
  try {
    await fixture.route(page, baseURL!);
    await routeHead(page, fixture);
    await page.route('**/api/v2/agents/agt_contract/queued-inputs', (route) =>
      route.fulfill({
        json: {
          object: 'cma.agent.queued_inputs',
          agent_id: 'agt_contract',
          data: [],
          next_after: null,
        },
      }),
    );
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/agents/agt_contract');
    await expect(page.getByRole('button', { name: 'Show Agent files', exact: true })).toBeVisible();
    await expect(page.getByRole('complementary', { name: 'Agent computer' })).toBeHidden();
    await settleShell(page, 1440, 272);
    await expect(page.locator('.agent-content h2')).toHaveText('Example');
    await expect(
      page.locator('.message--user').getByRole('button', { name: /^(Helpful|Needs improvement)$/ }),
    ).toHaveCount(0);
    await expect(
      page
        .locator('.message--assistant')
        .getByRole('button', { name: /^(Helpful|Needs improvement)$/ }),
    ).toHaveCount(2);
    const measurements = () =>
      page.evaluate(() => {
        const sample = (selector: string) => {
          const element = document.querySelector(selector)!;
          const style = getComputedStyle(element);
          return { size: parseFloat(style.fontSize), line: parseFloat(style.lineHeight) };
        };
        return {
          text: [
            '.message--user p',
            '.agent-content p',
            '.agent-content h2',
            '.agent-content code',
            '.agent-content pre',
            '.agent-content li',
            '.agent-content table',
          ].map(sample),
          avatar: document.querySelector('.message__avatar')!.getBoundingClientRect().width,
          padding: getComputedStyle(document.querySelector('.message-stream')!).paddingLeft,
          pageOverflow: document.documentElement.scrollWidth > innerWidth,
        };
      });
    const baseline = await measurements();
    for (const [name, factor] of [
      ['Small', 0.9],
      ['Large', 1.15],
      ['Medium', 1],
    ] as const) {
      await page.getByRole('button', { name: /account menu/i }).click();
      await page
        .getByRole('group', { name: 'System text size' })
        .getByRole('menuitemradio', { name })
        .click();
      await page.keyboard.press('Escape');
      await expect(page.locator('.menu-popover')).toHaveCount(0);
      const current = await measurements();
      for (let index = 0; index < baseline.text.length; index++) {
        expect(current.text[index]!.size).toBeCloseTo(baseline.text[index]!.size * factor, 2);
        expect(current.text[index]!.line).toBeCloseTo(baseline.text[index]!.line * factor, 2);
      }
      expect(current.avatar).toBe(baseline.avatar);
      expect(current.padding).toBe(baseline.padding);
      expect(current.pageOverflow).toBe(false);
      await page.setViewportSize({ width: 320, height: 900 });
      await settleShell(page, 320, 0);
      await insideViewport(page.getByRole('textbox', { name: 'Message', exact: true }));
      expect((await measurements()).pageOverflow).toBe(false);
      await page.screenshot({
        path: info.outputPath(`conversation-${name.toLowerCase()}-320.png`),
      });
      await page.setViewportSize({ width: 1440, height: 900 });
      await settleShell(page, 1440, 272);
    }
    expect(fixture.writes).toEqual([]);
    expect(fixture.boundary.writes).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

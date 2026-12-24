import { expect, test } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

for (const sameInstant of [false, true]) {
  test(`LOCAL tool timing preserves recorded intervals through streaming and reload (sameInstant=${sameInstant})`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    const start = '2026-11-05T14:33:00.000Z';
    const tools = [
      {
        id: 'command',
        title: 'Check fixture',
        kind: 'execute',
        end: '2026-11-05T14:33:00.550Z',
        duration: '0.6s',
      },
      {
        id: 'read',
        title: 'Read fixture',
        kind: 'read',
        end: '2026-11-05T14:33:00.020Z',
        duration: '<0.1s',
      },
      {
        id: 'search',
        title: 'Search fixture',
        kind: 'search',
        end: sameInstant ? start : '2026-11-05T14:33:00.550Z',
        duration: sameInstant ? '<0.1s' : '0.6s',
      },
    ];
    try {
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeVisible();
      await expect.poll(() => fixture.streams.size).toBe(1);
      fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      for (const tool of tools)
        fixture.append(
          {
            type: 'tool_started',
            call_id: tool.id,
            title: tool.title,
            kind: tool.kind,
            status: 'running',
          },
          null,
          start,
        );
      await expect(page.locator('.tool-call__duration')).toHaveCount(0);
      for (const tool of tools)
        fixture.append(
          { type: 'tool_updated', call_id: tool.id, status: 'completed', title: null },
          null,
          tool.end,
        );
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      const inspect = async () => {
        await page.getByRole('button', { name: 'View activity' }).click();
        const dialog = page.getByRole('dialog', { name: 'Activity' });
        const rows = dialog.getByRole('article');
        await expect(rows).toHaveCount(3);
        for (const width of [1440, 390, 320]) {
          await page.setViewportSize({ width, height: 900 });
          await expect
            .poll(() => dialog.evaluate((node) => node.scrollWidth - node.clientWidth))
            .toBe(0);
        }
        for (const [index, tool] of tools.entries()) {
          const row = rows.nth(index);
          await expect(row.getByTitle('Recorded tool interval')).toHaveText(tool.duration);
          await expect(row.getByText('Completed', { exact: true })).toBeVisible();
        }
        await expect(dialog.getByText('0.0s', { exact: true })).toHaveCount(0);
        await page.keyboard.press('Escape');
      };
      await inspect();
      await page.reload();
      await inspect();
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

for (const application of ['Browser', 'Desktop']) {
  test(`LOCAL tool timing keeps ${application} step times readable with a same-second action`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    const start = '2026-11-05T14:33:00Z';
    const title =
      application === 'Browser' ? 'cma-browser navigate https://example.test' : 'xdotool click 1';
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    for (const id of ['known', 'fast']) {
      fixture.append(
        { type: 'tool_started', call_id: id, title, kind: 'execute', status: 'running' },
        null,
        start,
      );
      fixture.append(
        { type: 'tool_updated', call_id: id, title: null, status: 'completed' },
        null,
        id === 'known' ? '2026-11-05T14:33:02Z' : start,
      );
    }
    fixture.append({ type: 'turn_completed', turn_sequence: 1 });
    try {
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      await page.getByRole('button', { name: 'View activity' }).click();
      const dialog = page.getByRole('dialog', { name: 'Activity' });
      const steps = dialog.getByRole('button', { name: /^Command \d/ });
      await expect(steps).toHaveCount(2);
      await expect(dialog.getByText('<1s', { exact: true })).toBeVisible();
      for (const width of [1440, 390, 320]) {
        await page.setViewportSize({ width, height: 900 });
        await expect
          .poll(() => dialog.evaluate((node) => node.scrollWidth - node.clientWidth))
          .toBe(0);
      }
      for (const step of await steps.all()) await step.press('Enter');
      await expect(dialog.locator('time')).toHaveCount(2);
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

for (const scenario of [
  {
    name: 'mixed command and read',
    tools: [
      { title: 'Check fixture', kind: 'execute' },
      { title: 'Read fixture', kind: 'read' },
    ],
    finish: '2026-11-05T14:33:00.020Z',
  },
  {
    name: 'Browser steps',
    tools: [
      { title: 'cma-browser navigate https://example.test', kind: 'execute' },
      { title: `cma-browser input '{"kind":"click","x":40,"y":20}'`, kind: 'execute' },
      { title: `cma-browser input '{"kind":"key","key":"Enter"}'`, kind: 'execute' },
    ],
    finish: '2026-11-05T14:33:19.000Z',
  },
]) {
  test(`LOCAL tool timing keeps partial coverage visible for ${scenario.name} with Large text`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    const start = '2026-11-05T14:33:00.000Z';
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    scenario.tools.forEach((tool, index) => {
      fixture.append(
        {
          ...tool,
          type: 'tool_started',
          call_id: `tool-${index}`,
          status: index === 0 ? 'running' : 'completed',
        },
        null,
        start,
      );
    });
    fixture.append(
      { type: 'tool_updated', call_id: 'tool-0', title: null, status: 'completed' },
      null,
      scenario.finish,
    );
    fixture.append({ type: 'turn_completed', turn_sequence: 1 });
    try {
      await page.setViewportSize({ width: 390, height: 844 });
      await page.addInitScript(() => localStorage.setItem('cma:system-text-size', 'large'));
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      await expect(page.locator('html')).toHaveAttribute('data-system-text-size', 'large');
      await page.getByRole('button', { name: 'View activity' }).click();
      const dialog = page.getByRole('dialog', { name: 'Activity' });
      const steps = dialog.getByRole('article');
      await expect(steps).toHaveCount(scenario.tools.length);
      const timing = dialog.getByTitle('Recorded tool interval');
      await expect(timing).toHaveCount(1);
      await expect(timing).toBeInViewport({ ratio: 1 });
      await expect
        .poll(() => dialog.evaluate((node) => node.scrollWidth - node.clientWidth))
        .toBe(0);
      const timedStep = steps.filter({ has: page.getByTitle('Recorded tool interval') });
      await timedStep.getByRole('button').press('Enter');
      await expect(timedStep.getByText(scenario.tools[0]!.title, { exact: true })).toBeVisible();
    } finally {
      await fixture.close(page);
    }
  });
}

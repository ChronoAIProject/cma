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
    const summary = `Ran 1 command · Read 1 file · Searched 1 time ${sameInstant ? '0.6s' : '1.1s'}`;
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
        const group = page.getByRole('button', { name: summary, exact: true });
        await expect(group).toBeVisible();
        await group.click();
        await expect(page.locator('.agent-event--tool')).toHaveCount(3);
        for (const width of [1440, 390, 320]) {
          await page.setViewportSize({ width, height: 900 });
          await expect
            .poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1))
            .toBe(true);
        }
        for (const tool of tools) {
          const row = page.getByRole('article', { name: `Tool call: ${tool.title}`, exact: true });
          await expect(row.getByText(tool.duration, { exact: true })).toBeVisible();
          await expect(row.getByRole('img', { name: 'Completed' })).toBeVisible();
        }
        await expect(
          page.locator('.tool-call__duration').filter({ hasText: /^0\.0s$/ }),
        ).toHaveCount(0);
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
      const summary = page.getByRole('button', {
        name: `Checked it in ${application} · 2 steps 2s`,
        exact: true,
      });
      await summary.click();
      await expect(page.locator('.tool-call__screen')).toHaveCount(2);
      await expect(page.locator('.tool-call__screen time')).toHaveCount(2);
      await expect(page.getByText('<1s', { exact: true })).toBeVisible();
      for (const width of [1440, 390, 320]) {
        await page.setViewportSize({ width, height: 900 });
        await expect
          .poll(() =>
            page.locator('.tool-call__screen').evaluateAll((rows) =>
              rows.every((row) => {
                const literal = row.querySelector('.tool-call__literal')!.getBoundingClientRect();
                const time = row.querySelector('time')!.getBoundingClientRect();
                return literal.width > 0 && time.right <= row.getBoundingClientRect().right + 1;
              }),
            ),
          )
          .toBe(true);
      }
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
    label: 'Ran 1 command · Read 1 file',
    coverage: '<0.1s · 1/2 timed',
    tooltip: 'Sum of recorded tool intervals · 1/2 timed',
  },
  {
    name: 'Browser steps',
    tools: [
      { title: 'cma-browser navigate https://example.test', kind: 'execute' },
      { title: `cma-browser input '{"kind":"click","x":40,"y":20}'`, kind: 'execute' },
      { title: `cma-browser input '{"kind":"key","key":"Enter"}'`, kind: 'execute' },
    ],
    finish: '2026-11-05T14:33:19.000Z',
    label: 'Checked it in Browser · 3 steps',
    coverage: '19s · 1/3 timed',
    tooltip: 'Recorded interval from earliest start to latest finish · 1/3 timed',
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
      const group = page.getByRole('button', {
        name: `${scenario.label} ${scenario.coverage}`,
        exact: true,
      });
      const timing = group.getByTitle(scenario.tooltip, { exact: true });
      await expect(timing).toHaveText(scenario.coverage);
      await expect(timing).toBeInViewport({ ratio: 1 });
      await expect
        .poll(() =>
          timing.evaluate((element) => {
            const range = document.createRange();
            range.selectNodeContents(element);
            const bounds = range.getBoundingClientRect();
            const button = element.closest('button')!.getBoundingClientRect();
            return (
              bounds.left >= button.left - 1 &&
              bounds.right <= button.right + 1 &&
              bounds.top >= button.top - 1 &&
              bounds.bottom <= button.bottom + 1 &&
              document.documentElement.scrollWidth <= innerWidth + 1
            );
          }),
        )
        .toBe(true);

      await group.click();
      const recorded = page.getByRole('article', {
        name: `Tool call: ${scenario.tools[0]!.title}`,
        exact: true,
      });
      await expect(recorded.getByTitle('Recorded tool interval')).toBeVisible();
      for (const tool of scenario.tools.slice(1)) {
        const untimed = page.getByRole('article', {
          name: `Tool call: ${tool.title}`,
          exact: true,
        });
        await expect(untimed.getByTitle('Recorded tool interval')).toHaveCount(0);
      }
    } finally {
      await fixture.close(page);
    }
  });
}

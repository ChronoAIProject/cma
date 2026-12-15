import { test, expect } from '@playwright/test';
import { cursor, LocalAgentV2 } from './agent-v2.fixture';

test('LOCAL scoped environment refresh withdraws existing output and keeps Screen absent after browser availability changes', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  let availability = 'not_enabled';
  let outputAvailability = 'available';
  try {
    fixture.append({ type: 'turn_started', turn_sequence: 1 });
    fixture.append({
      type: 'tool_started',
      call_id: 'scoped-command',
      title: 'cma-browser navigate',
      kind: 'execute',
      status: 'in_progress',
    });
    fixture.append({
      type: 'tool_output_reported',
      call_id: 'scoped-command',
      output: { text: 'environment-proof', truncated: false },
    });
    await page.setViewportSize({ width: 1600, height: 1000 });
    await fixture.route(page, baseURL!);
    await page.route('**/api/v2/ui/task-experience', (route) =>
      route.fulfill({
        json: {
          object: 'cma.ui.task_experience',
          schema_version: 1,
          account_id: fixture.owner,
          capabilities: {
            task_home_admission: false,
            suggested_followup_admission: false,
            desktop_enable: true,
            browser_takeover: true,
          },
        },
      }),
    );
    await page.route('**/api/v2/agents/agt_contract/events/head', (route) =>
      route.fulfill({
        json: {
          object: 'cma.agent.event_head',
          schema_version: 1,
          agent_id: 'agt_contract',
          incarnation: 'a'.repeat(64),
          through_cursor: cursor(fixture.items.length),
          active_turn: null,
        },
      }),
    );
    await page.route('**/api/v1/agents/agt_contract/files/tree**', (route) =>
      route.fulfill({ json: { path: '', entries: [] } }),
    );
    await page.route('**/api/v1/agents/agt_contract/environment', (route) =>
      route.fulfill({
        json: {
          agent_id: 'agt_contract',
          policy_revision: 1,
          runtime_incarnation: 'b'.repeat(64),
          revalidate_at: null,
          files: {
            state: 'available',
            reason: 'authorized_mounted_home',
            scope: 'mounted_home',
            writable: true,
          },
          operation_output: {
            state: outputAvailability,
            reason: 'recorded_output_only',
            scope: 'agent_turn_history',
            writable: false,
          },
          browser: {
            state: availability,
            reason: 'browser_disabled',
            scope: 'agent_runtime',
            writable: false,
          },
          replay: {
            state: 'unsupported',
            reason: 'not_supported_by_contract',
            scope: 'none',
            writable: false,
          },
          control: {
            state: 'unsupported',
            reason: 'not_supported_by_contract',
            scope: 'none',
            writable: false,
          },
        },
      }),
    );
    const screenRequests: string[] = [];
    const recoveryReads: string[] = [];
    const desktopSockets: string[] = [];
    page.on('websocket', (socket) => {
      const path = new URL(socket.url()).pathname;
      if (path.includes('/agents/agt_contract/desktop')) desktopSockets.push(path);
    });
    page.on('request', (request) => {
      const url = new URL(request.url());
      if (/\/agents\/agt_contract\/(browser|desktop)(\/|$)/.test(url.pathname))
        screenRequests.push(url.pathname);
      if (url.searchParams.has('computer_recovery')) recoveryReads.push(url.pathname);
    });
    await page.goto('/agents/agt_contract');
    await page.getByRole('button', { name: 'Show Agent files', exact: true }).click();
    await expect(page.getByRole('button', { name: 'Show Agent computer' })).toHaveCount(0);
    const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
    await expect(computer.getByRole('tab', { name: 'Files' })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await expect(computer.getByRole('button', { name: 'New file', exact: true })).toBeEnabled();
    const refreshed = page.waitForResponse(async (response) => {
      const url = new URL(response.url());
      if (url.pathname !== '/api/v1/agents/agt_contract/environment' || !response.ok())
        return false;
      return (await response.json()).browser.state === 'available';
    });
    availability = 'available';
    await page.evaluate(() => window.dispatchEvent(new Event('focus')));
    await refreshed;
    await expect(computer.getByRole('tab', { name: 'Screen', includeHidden: true })).toHaveCount(0);
    await expect(computer.locator('iframe, video, canvas')).toHaveCount(0);
    await computer.getByRole('tab', { name: 'Operations' }).click();
    await expect(computer.locator('pre')).toHaveText('environment-proof');
    outputAvailability = 'forbidden';
    await page.evaluate(() => window.dispatchEvent(new Event('focus')));
    await expect(computer.getByText('Operation output access is not permitted.')).toBeVisible();
    await expect(computer.locator('pre')).toHaveCount(0);
    fixture.append({
      type: 'tool_output_reported',
      call_id: 'scoped-command',
      output: { text: 'late environment-proof', truncated: false },
    });
    await expect(computer.locator('pre')).toHaveCount(0);
    expect(screenRequests).toEqual([]);
    expect(recoveryReads).toEqual([]);
    expect(desktopSockets).toEqual([]);
    expect(fixture.writes).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

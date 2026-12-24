import { expect, test } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { environments, expand, resourceRow, taskAdmission } from './resource-lifecycle.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`LOCAL Workspace and Agent creation at ${width}px in ${theme}`, () => {
      test.beforeEach(async ({ page }) => {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      });

      test('keeps parent paths and names the selected task target', async ({ page, baseURL }) => {
        const fixture = new LocalStartup();
        const first = fixture.workspace;
        const second = {
          ...first,
          id: 'wks_second',
          name: 'Second workspace',
          path: '/home/cma/second',
          agents: [],
          worktrees: [],
          agent_count: 0,
          worktree_count: 0,
        };
        const cwd = fixture.agent.worktree.path;
        fixture.workspace = {
          ...first,
          agents: first.agents.map((agent) => ({
            ...agent,
            runtime_metadata: { working_directory: cwd },
          })),
        };
        fixture.agent = { ...fixture.agent, runtime_metadata: { working_directory: cwd } };
        fixture.sandbox = { ...fixture.sandbox, workspaces: [fixture.workspace, second] };
        await fixture.route(page, baseURL!);
        await taskAdmission(page);
        await page.route(`**/api/v1/workspaces/${second.id}`, (route) =>
          route.fulfill({ json: second }),
        );
        const creates: unknown[] = [];
        await page.route('**/api/agent-manager/v1/agents', (route) => {
          expect(route.request().method()).toBe('POST');
          creates.push(route.request().postDataJSON());
          return route.fulfill({ status: 202, json: { id: 'fixture-task', status: 'queued' } });
        });
        await page.route('**/api/agent-manager/v1/agent-lifecycle/fixture-task', (route) =>
          route.fulfill({
            json: { id: 'fixture-task', status: 'queued', phase: 'sandbox_runtime', events: [] },
          }),
        );

        const sandboxUrl = `/sandboxes/${fixture.sandbox.id}`;
        await page.goto(sandboxUrl);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        await environments(page);
        await expand(resourceRow(page, 'sandbox', fixture.sandbox.id));
        const parent = resourceRow(page, 'workspace', first.id);
        await expand(parent);
        const options = parent.getByRole('button', {
          name: `Options for ${first.path}`,
          exact: true,
        });
        await expect(options).toBeVisible();
        await resourceRow(page, 'agent', fixture.agent.id).getByRole('link').click();
        await expect(page).toHaveURL(new RegExp(`/agents/${fixture.agent.id}$`));
        if (!(await parent.isVisible())) await environments(page);
        await expect(options).toBeVisible();
        await expect(parent.getByText(first.path, { exact: true })).toBeVisible();
        await expect(parent.getByText(cwd, { exact: true })).toHaveCount(0);

        await page.goto(sandboxUrl);
        await page.getByRole('tab', { name: 'Machine', exact: true }).click();
        const dialog = page.getByRole('dialog', { name: 'New task', exact: true });
        for (const workspace of [first, second]) {
          const launch = page.getByRole('button', {
            name: `New agent in ${workspace.name}`,
            exact: true,
          });
          await launch.focus();
          await page.keyboard.press('Enter');
          await expect(
            dialog.getByRole('heading', { name: `New task in Workspace ${workspace.name}` }),
          ).toBeAttached();
          await expect(
            dialog.getByText(`Creating in Workspace ${workspace.name}`, { exact: true }),
          ).toBeVisible();
          await expect(
            dialog.getByText(`Creating in Workspace ${workspace.id}`, { exact: true }),
          ).toHaveCount(0);
          if (workspace === first) {
            await page.keyboard.press('Escape');
            await expect(dialog).toHaveCount(0);
            await expect(launch).toBeFocused();
          }
        }
        await dialog
          .getByRole('textbox', { name: 'Your task' })
          .fill('Review the selected workspace');
        const start = dialog.getByRole('button', { name: 'Start task', exact: true });
        await expect(start).toBeEnabled();
        await start.focus();
        await page.keyboard.press('Enter');
        await expect
          .poll(() => creates)
          .toEqual([
            expect.objectContaining({
              workspace_id: second.id,
              initial_message: 'Review the selected workspace',
            }),
          ]);
        await expect(start).toHaveCount(0);
        await expect(dialog.locator(':focus')).toHaveCount(1);
        expect(fixture.writes).toEqual([]);
        expect(fixture.unexpected).toEqual([]);
        expect(fixture.errors).toEqual([]);
      });

      test('labels the repository field in the shared caption style', async ({ page, baseURL }) => {
        const fixture = new LocalStartup();
        await fixture.route(page, baseURL!);
        await page.goto(`/sandboxes/${fixture.sandbox.id}`);
        await page.getByRole('tab', { name: 'Machine', exact: true }).click();
        await page
          .getByRole('button', { name: `New agent in ${fixture.workspace.name}`, exact: true })
          .click();
        await page
          .getByRole('dialog', { name: 'New task', exact: true })
          .getByRole('button', { name: 'Create agent without a task' })
          .click();
        const dialog = page.getByRole('dialog', { name: 'New agent', exact: true });
        const label = dialog.getByText('GitHub repository (optional)', { exact: true });
        await expect(label).toHaveCSS('font-size', '12px');
        await expect(label).toHaveCSS('font-weight', '500');
        await expect(label).toHaveCSS('line-height', '18px');
        await expect(label).toHaveCSS('text-transform', 'none');
        const caption = await dialog.evaluate((node) => {
          const probe = node.appendChild(document.createElement('span'));
          probe.style.color = 'var(--dsw-alias-label-caption)';
          const { color } = getComputedStyle(probe);
          probe.remove();
          return color;
        });
        await expect(label).toHaveCSS('color', caption);
      });

      test('clears an old workspace name conflict and retains submit focus', async ({
        page,
        baseURL,
      }) => {
        const fixture = new LocalStartup();
        await fixture.route(page, baseURL!);
        const requests: { name: string; key?: string }[] = [];
        let release!: () => void;
        const held = new Promise<void>((resolve) => {
          release = resolve;
        });
        await page.route('**/api/v1/sandboxes/*/workspaces/inline', async (route) => {
          const { name } = route.request().postDataJSON() as { name: string };
          requests.push({ name, key: route.request().headers()['idempotency-key'] });
          if (name === fixture.workspace.name) {
            await held;
            return route.fulfill({
              status: 409,
              json: { status: 409, code: 'workspace_name_conflict', detail: 'Name in use' },
            });
          }
          return route.fulfill({ status: 201, json: { ...fixture.workspace, name } });
        });
        await page.goto(`/sandboxes/${fixture.sandbox.id}`);
        await page.getByRole('tab', { name: 'Machine' }).click();
        const open = page
          .getByRole('tabpanel', { name: 'Machine', exact: true })
          .getByRole('button', { name: 'Add workspace', exact: true });
        await open.click();
        const dialog = page.getByRole('dialog', { name: 'New workspace', exact: true });
        const name = dialog.getByRole('textbox', { name: 'Workspace name' });
        await name.fill(fixture.workspace.name);
        const submit = dialog.getByRole('button', { name: 'Create workspace', exact: true });
        await submit.focus();
        await page.keyboard.press('Enter');
        const creating = dialog.getByRole('button', { name: 'Creating', exact: true });
        await expect(creating).toBeFocused();
        await expect(creating).toHaveAttribute('aria-disabled', 'true');
        await page.keyboard.press('Enter');
        release();
        const alert = dialog.getByRole('alert');
        await expect(alert).toContainText('This workspace name is already in use');
        await expect(submit).toBeFocused();
        await expect(name).toHaveAccessibleDescription(/already in use/);
        await name.fill('available-workspace');
        await expect(name).toBeFocused();
        await expect(alert).toHaveCount(0);
        await submit.focus();
        await page.keyboard.press('Enter');
        await expect
          .poll(() => requests.map(({ name }) => name))
          .toEqual([fixture.workspace.name, 'available-workspace']);
        await expect(dialog).toHaveCount(0);
        expect(requests[0]?.key).toBeTruthy();
        expect(requests[1]?.key).toBeTruthy();
        expect(requests[0]?.key).not.toBe(requests[1]?.key);
        expect(fixture.unexpected).toEqual([]);
        expect(fixture.errors).toEqual([]);
      });

      test('holds the completion announcement while the follow-up waits for the Sandbox', async ({
        page,
        baseURL,
      }) => {
        const fixture = new LocalStartup();
        fixture.events = [
          { seq: 1, appended_at: localTime, kind: { type: 'turn_started', turn_sequence: 1 } },
          {
            seq: 2,
            appended_at: localTime,
            kind: { type: 'owner_message', content: 'Earlier question' },
          },
          {
            seq: 3,
            appended_at: localTime,
            kind: { type: 'agent_message', content: 'Earlier answer' },
          },
          { seq: 4, appended_at: localTime, kind: { type: 'turn_completed', turn_sequence: 1 } },
        ];
        const active = fixture.sandbox;
        const ready = fixture.agent;
        await fixture.route(page, baseURL!);
        let finish!: () => void;
        const run = new Promise<void>((resolve) => {
          finish = resolve;
        });
        const sends: unknown[] = [];
        await page.route('**/api/v1/agui/run', async (route) => {
          const body = route.request().postDataJSON();
          sends.push(body);
          fixture.sandbox = { ...active, status: 'reviving' };
          fixture.agent = {
            ...ready,
            status: 'paused',
            sandbox: { ...ready.sandbox, status: 'reviving' },
          };
          await run;
          fixture.sandbox = active;
          fixture.agent = ready;
          fixture.events.push(
            { seq: 5, appended_at: localTime, kind: { type: 'turn_started', turn_sequence: 5 } },
            {
              seq: 6,
              appended_at: localTime,
              kind: { type: 'owner_message', content: 'Follow-up question' },
            },
            {
              seq: 7,
              appended_at: localTime,
              kind: { type: 'agent_message', content: 'Follow-up answer' },
            },
            { seq: 8, appended_at: localTime, kind: { type: 'turn_completed', turn_sequence: 5 } },
          );
          return route.fulfill({
            contentType: 'text/event-stream',
            body: ['RUN_STARTED', 'RUN_FINISHED']
              .map(
                (type) =>
                  `data: ${JSON.stringify({ type, threadId: body.threadId, runId: '5', outcome: { type: 'complete' } })}\n\n`,
              )
              .join(''),
          });
        });
        await page.goto(`/agents/${fixture.agent.id}`);
        const completedText = 'Turn completed.';
        const completion = page.getByRole('main').getByText(completedText, { exact: true });
        const announcement = page
          .locator('[data-live-announcer] [aria-live="polite"]')
          .getByText(completedText, { exact: true });
        await expect(completion).toHaveCount(1);
        await expect(announcement).toHaveCount(1);
        fixture.sandbox = {
          ...active,
          status: 'paused',
          lifecycle: {
            pause: { allowed: false, reason: 'not_active' },
            revive: { allowed: true },
          },
        };
        fixture.agent = {
          ...ready,
          status: 'paused',
          sandbox: { ...ready.sandbox, status: 'paused' },
        };
        await page.reload();
        const composer = page.getByRole('textbox', { name: 'Message', exact: true });
        await composer.fill('Follow-up question');
        await composer.press('Enter');
        await expect.poll(() => sends.length).toBe(1);
        await expect(
          page.getByRole('region', { name: 'Sandbox recovery' }).getByRole('status'),
        ).toContainText('Resuming', { timeout: 12_000 });
        await expect(page.getByText('Earlier answer', { exact: true })).toBeVisible();
        await expect(page.getByText('Follow-up question', { exact: true })).toBeVisible();
        await expect(composer).toBeFocused();
        await expect(completion).toHaveCount(0);
        await expect(announcement).toHaveCount(0);
        const response = page.waitForResponse('**/api/v1/agui/run');
        finish();
        await response;
        await page.reload();
        await expect(page.getByText('Follow-up answer', { exact: true })).toBeVisible();
        await expect(completion).toHaveCount(1);
        await expect(announcement).toHaveCount(1);
        expect(fixture.writes).toEqual([]);
        expect(fixture.unexpected).toEqual([]);
        expect(fixture.errors).toEqual([]);
      });
    });
  }
}

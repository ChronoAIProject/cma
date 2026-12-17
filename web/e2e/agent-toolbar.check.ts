import { test, expect } from '@playwright/test';
import { createHash } from 'node:crypto';
import { cursor, LocalAgentV2 } from './agent-v2.fixture';

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark']) {
    test(`LOCAL compact toolbar and Files retain live chat at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      fixture.boundary.agent = {
        ...fixture.boundary.agent,
        workspace: {
          ...fixture.boundary.agent.workspace,
          source: { type: 'git_repository', url: 'https://github.com/example/project.git' },
        },
        worktree: { ...fixture.boundary.agent.worktree, branch: 'feature/retry-policy' },
      };
      fixture.append({ type: 'turn_started', turn_sequence: 1 });
      fixture.append({ type: 'message', role: 'user', content: 'Review the recorded output.' });
      fixture.append({
        type: 'tool_started',
        call_id: 'check',
        title: 'Check the result',
        kind: 'execute',
        status: 'running',
      });
      fixture.append({
        type: 'tool_updated',
        call_id: 'check',
        title: null,
        status: 'completed',
        output: { text: 'Recorded check output', truncated: false },
      });
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      try {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await fixture.route(page, baseURL!);
        await page.route('**/api/v1/agents/agt_contract/environment', (route) =>
          route.fulfill({
            status: 404,
            json: {
              type: 'about:blank',
              title: 'Not found',
              status: 404,
              code: 'not_found',
              detail: 'Route unavailable',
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
        const contents = Buffer.from('# Notes\n');
        await page.route('**/api/v1/agents/agt_contract/files/tree**', (route) => {
          const path = new URL(route.request().url()).searchParams.get('path') ?? '';
          return route.fulfill({
            json: {
              path,
              entries: ['README.md', 'long-file-name-that-needs-to-stay-in-one-row.txt'].map(
                (name) => ({
                  path: path ? `${path}/${name}` : name,
                  name,
                  kind: 'file',
                  size_bytes: contents.length,
                  hidden: false,
                }),
              ),
            },
          });
        });
        await page.route('**/api/v1/agents/agt_contract/files/content**', (route) =>
          route.fulfill({
            json: {
              path: new URL(route.request().url()).searchParams.get('path'),
              content_base64: contents.toString('base64'),
              size_bytes: contents.length,
              sha256: createHash('sha256').update(contents).digest('hex'),
            },
          }),
        );
        await page.goto('/agents/agt_contract');
        const message = page.getByRole('textbox', { name: 'Message', exact: true });
        await expect(message).toBeEnabled();
        await page.evaluate(
          (value) => document.body.toggleAttribute('data-ds-dark-theme', value === 'dark'),
          theme,
        );
        await message.fill('Keep this message and conversation while browsing files.');
        const field = await message.elementHandle();
        const openFiles = page.getByRole('button', { name: 'Show Agent files', exact: true });
        const desktop = page.getByRole('button', { name: 'Show Agent computer', exact: true });
        await expect(desktop).toHaveCount(0);
        const terminal = page.getByRole('button', { name: 'Terminal output', exact: true });
        const header = page.locator('.agent-toolbar');
        await expect(header.getByRole('button', { name: /Agent details/i })).toHaveCount(0);
        await expect(page.getByRole('complementary', { name: 'Agent details' })).toHaveCount(0);
        await expect(header.getByRole('link', { name: /^Sandbox ·/ })).toHaveAttribute(
          'href',
          `/sandboxes/${fixture.boundary.sandbox.id}`,
        );
        await expect(header.locator('.agent-toolbar__identity > span')).toHaveCSS('width', '48px');
        if (width === 390) {
          const repository = header.locator('.agent-toolbar__repository');
          await expect(repository).toHaveText('example/project · feature/retry-policy');
          await page.evaluate(() => document.fonts.ready);
          const bounds = (await header.boundingBox())!;
          const status = (await header.locator('.agent-toolbar__status').boundingBox())!;
          const actions = (await header.locator('.agent-toolbar__actions').boundingBox())!;
          expect((await repository.boundingBox())!.x - bounds.x).toBe(28);
          expect(bounds.height).toBeLessThanOrEqual(171);
          const repositoryText = repository.locator('span');
          expect(
            await repositoryText.evaluate((label) => label.scrollWidth <= label.clientWidth),
          ).toBe(true);
          expect(status.y + status.height).toBeLessThanOrEqual(bounds.y + bounds.height);
          expect(actions.y + actions.height).toBeLessThanOrEqual(bounds.y + bounds.height);

          await page.setViewportSize({ width: 195, height: 422 });
          await expect
            .poll(() => page.evaluate(() => document.documentElement.scrollWidth - innerWidth))
            .toBe(0);
          await expect
            .poll(() =>
              page.locator('.agent-surface__conversation').evaluate((node) => node.clientHeight),
            )
            .toBeGreaterThanOrEqual(64);
          await page.setViewportSize({ width, height: 844 });
        }
        for (const [control, label] of [
          [openFiles, 'Files'],
          [terminal, 'Terminal'],
        ] as const) {
          const text = control.getByText(label, { exact: true });
          if (width === 1440) await expect(text).toBeVisible();
          else await expect(text).toBeHidden();
        }
        const bubble = page.locator('.message--user .message__body > p');
        const stream = page.locator('.message-stream');
        await expect
          .poll(async () => {
            const axis = await stream.evaluate(
              (node) =>
                node.getBoundingClientRect().right -
                parseFloat(getComputedStyle(node).paddingRight),
            );
            const box = (await bubble.boundingBox())!;
            return box.x + box.width - axis;
          })
          .toBeCloseTo(0, 0);
        await message.focus();
        await message.press('Tab');
        await page.keyboard.press('Shift+Tab');
        await expect(message).toBeFocused();
        await expect(message).toHaveCSS('outline-style', 'none');
        const composer = page.locator('.agent-composer__box');
        await expect(composer).toHaveCSS('outline-style', 'none');
        const outerRing = await composer.evaluate((element) => {
          const swatch = document.createElement('span');
          swatch.hidden = true;
          swatch.style.boxShadow = '0 0 0 4px var(--dsw-alias-state-business-primary)';
          element.append(swatch);
          const expected = getComputedStyle(swatch).boxShadow;
          swatch.remove();
          return expected;
        });
        expect(outerRing).toContain('0px 0px 0px 4px');
        await expect
          .poll(() => composer.evaluate((element) => getComputedStyle(element).boxShadow))
          .toContain(outerRing);
        const files = page.getByRole('complementary', { name: 'Agent computer', exact: true });
        await terminal.press('Enter');
        await expect(files.getByRole('tab', { name: 'Operations' })).toHaveAttribute(
          'aria-selected',
          'true',
        );
        await files.getByRole('button', { name: 'Close computer' }).click();
        await expect(terminal).toBeFocused();
        await openFiles.focus();
        await page.keyboard.press('Enter');
        await expect(files.getByRole('button', { name: 'README.md' })).toBeVisible();
        await expect(page.getByRole('dialog', { name: 'Files' })).toHaveCount(0);
        if (width === 1440) {
          const separator = page.getByRole('separator', { name: 'Resize the details column' });
          const initialWidth = Number(await separator.getAttribute('aria-valuenow'));
          await separator.focus();
          await page.keyboard.press('ArrowLeft');
          await expect
            .poll(async () => Number(await separator.getAttribute('aria-valuenow')))
            .toBeGreaterThan(initialWidth);
          const keyboardWidth = Number(await separator.getAttribute('aria-valuenow'));
          const bounds = (await separator.boundingBox())!;
          await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + 100);
          await page.mouse.down();
          await page.mouse.move(bounds.x - 80, bounds.y + 100, { steps: 8 });
          await page.mouse.up();
          await expect
            .poll(async () => Number(await separator.getAttribute('aria-valuenow')))
            .toBeGreaterThan(keyboardWidth);
        }
        await expect
          .poll(() =>
            files.evaluate((node) => {
              const box = node.getBoundingClientRect();
              return (
                box.left >= 0 &&
                box.right <= innerWidth + 1 &&
                box.bottom <= innerHeight + 1 &&
                node.scrollWidth <= node.clientWidth + 1
              );
            }),
          )
          .toBe(true);
        await files.getByRole('button', { name: 'README.md' }).click();
        await expect(files.getByRole('textbox', { name: 'Contents of README.md' })).toHaveValue(
          '# Notes\n',
        );
        await page.screenshot({ path: info.outputPath(`toolbar-files-${width}-${theme}.png`) });
        await page.getByRole('button', { name: 'Close computer', exact: true }).click();
        await expect(openFiles).toBeFocused();
        await expect(message).toHaveValue(
          'Keep this message and conversation while browsing files.',
        );
        expect(await message.evaluate((node, original) => node === original, field)).toBe(true);
        await openFiles.click();
        await expect(files.getByRole('textbox', { name: 'Contents of README.md' })).toHaveValue(
          '# Notes\n',
        );
        await expect(files.getByRole('tab', { name: 'Screen', exact: true })).toHaveCount(0);
        await page.getByRole('button', { name: 'Close computer', exact: true }).click();
        await expect(openFiles).toBeFocused();
        await page.screenshot({ path: info.outputPath(`conversation-${width}-${theme}.png`) });
        await header.getByRole('link', { name: /^Sandbox ·/ }).press('Enter');
        await expect(page.getByRole('tab', { name: 'Overview' })).toHaveAttribute(
          'aria-selected',
          'true',
        );
        await page.goBack();
        await expect(message).toHaveValue(
          'Keep this message and conversation while browsing files.',
        );
        await header.getByRole('button', { name: 'More Agent actions' }).click();
        await page.getByRole('menuitem', { name: 'Sandbox operation progress' }).press('Enter');
        await expect(page).toHaveURL(/#progress$/);
        await expect(page.locator('#progress')).toBeFocused();
        await page.goBack();
        await expect(message).toHaveValue(
          'Keep this message and conversation while browsing files.',
        );
        expect(fixture.writes).toEqual([]);
        expect(fixture.boundary.writes).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
        expect(fixture.errors).toEqual([]);
      } catch (error) {
        console.log({
          body: await page.locator('body').innerText(),
          errors: fixture.errors,
          unexpected: fixture.boundary.unexpected,
          boundaryErrors: fixture.boundary.errors,
        });
        throw error;
      } finally {
        await fixture.close(page);
      }
    });
  }
}

test('LOCAL Agent rename and system prompt updates keep the conversation mounted', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  let preferences = {
    title: 'Original Agent',
    system_prompt: 'Be concise.',
    prompt_supported: true,
    prompt_pending: false,
    revision: 1,
  };
  const writes: unknown[] = [];
  try {
    await fixture.route(page, baseURL!);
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
    await page.route('**/api/v1/agents/agt_contract/preferences', (route) => {
      if (route.request().method() === 'PATCH') {
        const body = route.request().postDataJSON() as {
          title?: string;
          system_prompt?: string;
          expected_revision: number;
        };
        expect(body.expected_revision).toBe(preferences.revision);
        expect(route.request().headers()['idempotency-key']).toBeTruthy();
        writes.push(body);
        preferences = { ...preferences, ...body, revision: preferences.revision + 1 };
      }
      return route.fulfill({ json: preferences });
    });
    await page.goto('/agents/agt_contract');
    const message = page.getByRole('textbox', { name: 'Message', exact: true });
    await expect(message).toBeEnabled();
    await message.fill('Keep my draft while changing Agent preferences.');
    const original = await message.elementHandle();
    await page.getByRole('button', { name: 'More Agent actions', exact: true }).click();
    await page.getByRole('menuitem', { name: 'Rename', exact: true }).click();
    await page.getByRole('textbox', { name: 'Agent name', exact: true }).fill('Research partner');
    await page
      .getByRole('dialog', { name: 'Rename Agent' })
      .getByRole('button', { name: 'Save', exact: true })
      .click();
    await expect(
      page.getByRole('heading', { name: 'Research partner', exact: true }),
    ).toBeVisible();
    await page.getByRole('button', { name: 'More Agent actions', exact: true }).click();
    await page.getByRole('menuitem', { name: 'Update system prompt', exact: true }).click();
    await page
      .getByRole('textbox', { name: 'Agent system prompt', exact: true })
      .fill('Be precise and cite your sources.');
    await page
      .getByRole('dialog', { name: 'Update system prompt' })
      .getByRole('button', { name: 'Save', exact: true })
      .click();
    await expect(page.getByRole('dialog', { name: 'Update system prompt' })).toHaveCount(0);
    expect(writes).toHaveLength(2);
    await expect(message).toHaveValue('Keep my draft while changing Agent preferences.');
    expect(await message.evaluate((node, previous) => node === previous, original)).toBe(true);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

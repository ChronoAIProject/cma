import { expect, test } from '@playwright/test';
import { cursor, LocalAgentV2 } from '../agent-v2.fixture';

test('opens a file preview through the current directory query', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('Missing fixture server URL');
  const fixture = new LocalAgentV2();
  const directory = 'example';
  const file = {
    path: `${directory}/notes.txt`,
    name: 'notes.txt',
    kind: 'file',
    size_bytes: 5,
    hidden: false,
  };
  const reads: string[] = [];
  fixture.append({
    type: 'runtime_metadata_changed',
    metadata: { working_directory: `/home/${directory}` },
  });
  try {
    await fixture.route(page, baseURL);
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
    await page.route('**/api/v1/agents/agt_contract/files**', (route) => {
      expect(route.request().method()).toBe('GET');
      const url = new URL(route.request().url());
      const path = url.searchParams.get('path') ?? '';
      if (url.pathname.endsWith('/tree')) {
        if (path === directory) reads.push('directory');
        return route.fulfill({ json: { path, entries: path === directory ? [file] : [] } });
      }
      expect(url.pathname).toMatch(/\/content$/);
      expect(path).toBe(file.path);
      reads.push('content');
      return route.fulfill({
        json: { path, size_bytes: 5, sha256: 'a'.repeat(64), content_base64: 'aGVsbG8=' },
      });
    });
    await page.goto('/agents/agt_contract');
    const showComputer = page.getByRole('button', { name: 'Show Agent files', exact: true });
    const hideComputer = page.getByRole('button', { name: 'Hide Agent files', exact: true });
    await expect(showComputer.or(hideComputer)).toBeVisible();
    if (await showComputer.isVisible()) await showComputer.click();
    const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
    await expect(computer.getByRole('tab', { name: 'Files', exact: true })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await expect(computer.getByLabel('Current directory')).toContainText('/home/example');
    await computer.getByRole('button', { name: file.name, exact: true }).click();
    await expect(computer.getByRole('textbox', { name: 'Contents of notes.txt' })).toHaveValue(
      'hello',
    );
    expect(reads).toEqual(['directory', 'content']);
  } finally {
    await fixture.close(page);
  }
});

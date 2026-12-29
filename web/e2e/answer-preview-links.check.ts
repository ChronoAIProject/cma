import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { expectShadow } from './helpers/shadow';

test('LOCAL a completed website answer keeps the HTML download and shows the local preview as text', async ({
  page,
  baseURL,
}) => {
  const html = '<!doctype html><title>Example site</title><h1>Example site</h1>';
  const mediaType = 'application/octet-stream';
  const item = {
    id: `delivery_${'a'.repeat(64)}`,
    reference: {
      agent_id: 'agt_contract',
      resource: { kind: 'live_file', path: 'index.html' },
      name: 'index.html',
      media_type: mediaType,
      size_bytes: Buffer.byteLength(html),
      sha256: createHash('sha256').update(html).digest('hex'),
    },
    status: 'unchecked',
  };
  const marker = Buffer.from(JSON.stringify(item.reference)).toString('base64url');
  const timestamp = '2026-11-03T01:00:00Z';
  const boundary = new LocalStartup();
  boundary.events = [
    { seq: 1, appended_at: timestamp, kind: { type: 'turn_started', turn_sequence: 1 } },
    {
      seq: 2,
      appended_at: timestamp,
      kind: { type: 'owner_message', content: 'Build a website.' },
    },
    {
      seq: 3,
      appended_at: timestamp,
      kind: {
        type: 'agent_message',
        content: `The website is ready.\n\n[Project notes](https://example.test/notes)\n\n[Preview the page](http://localhost:8080/index.html)\n\n[Reference](https://example.test/reference)\n<!--cma-deliverable:v1:${marker}-->`,
      },
    },
    { seq: 4, appended_at: timestamp, kind: { type: 'turn_completed', turn_sequence: 1 } },
  ];
  await boundary.route(page, baseURL!);
  await page.route('**/api/v1/agents/agt_contract/answers/**', (route) => {
    const path = decodeURIComponent(new URL(route.request().url()).pathname);
    const identity = { agent_id: 'agt_contract', answer_id: 'event:3', turn_sequence: 1 };
    if (path.endsWith('/download')) return route.fulfill({ contentType: mediaType, body: html });
    return route.fulfill({
      json: path.endsWith('/deliverables') ? { ...identity, items: [item] } : { ...identity, item },
    });
  });
  await page.goto('/agents/agt_contract');
  const answer = page.getByRole('article').filter({ hasText: 'The website is ready.' });
  await expect(answer.getByRole('link', { name: 'Reference' })).toHaveAttribute(
    'href',
    'https://example.test/reference',
  );
  await expect(answer.getByRole('link', { name: 'Preview the page' })).toHaveCount(0);
  await answer.getByRole('link', { name: 'Project notes' }).focus();
  await page.keyboard.press('Tab');
  await expect(answer.locator(':focus')).toContainText('Preview the page');
  const preview = answer.getByRole('group', { name: 'Preview the page' });
  await expect(preview).toBeFocused();
  await expect(preview).toHaveAccessibleDescription('This address works only inside the Sandbox.');
  await expect(preview).toHaveText(
    'Preview the page (This address works only inside the Sandbox.)',
  );
  await expectShadow(preview);
  expect(await preview.evaluate((element) => element.matches(':focus-visible'))).toBe(true);
  await page.keyboard.press('Enter');
  await expect(preview).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(answer.getByRole('link', { name: 'Reference' })).toBeFocused();
  const download = answer.getByRole('button', { name: 'Download index.html' });
  await expect(download).toBeEnabled();
  await download.focus();
  const saved = page.waitForEvent('download');
  await page.keyboard.press('Enter');
  const file = await saved;
  expect(file.suggestedFilename()).toBe('index.html');
  expect(await readFile((await file.path())!, 'utf8')).toBe(html);
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

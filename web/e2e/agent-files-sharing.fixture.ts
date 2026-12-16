import { createHash } from 'node:crypto';
import { expect, type Page } from '@playwright/test';

export const longName = 'research-findings-with-a-deliberately-long-filename-for-truncation.md';
const digest = (text: string) => createHash('sha256').update(text).digest('hex');

export async function files(page: Page, writable = true) {
  await page.route('**/api/v2/agents/agt_contract/events/head', (route) =>
    route.fulfill({ status: 404, json: { code: 'not_found' } }),
  );
  const contents = new Map([
    ['README.md', '# Research workspace\n\nFiles are persisted under /home.\n'],
    [longName, '# Findings\nA deliberately long filename should stay on one row.\n'],
    ['.dockerignore', 'node_modules\ntarget\n'],
    ['cma/notes.md', 'A nested workspace note.\n'],
  ]);
  const writes: { method: string; path: string }[] = [];
  await page.route('**/api/v1/agents/agt_contract/files**', async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    const path = url.searchParams.get('path') ?? '';
    if (request.method() === 'POST') {
      expect(writable).toBe(true);
      const body = request.postDataJSON();
      if (body.expected_sha256) expect(body.expected_sha256).toBe(digest(contents.get(body.path)!));
      const text = Buffer.from(body.content_base64, 'base64').toString();
      contents.set(body.path, text);
      writes.push({ method: 'POST', path: body.path });
      return route.fulfill({
        json: {
          path: body.path,
          size_bytes: Buffer.byteLength(text),
          sha256: digest(text),
          deleted: null,
        },
      });
    }
    if (request.method() === 'DELETE') {
      expect(writable).toBe(true);
      contents.delete(path);
      writes.push({ method: 'DELETE', path });
      return route.fulfill({ json: { path, deleted: true } });
    }
    if (url.pathname.endsWith('/tree')) {
      const prefix = path ? `${path}/` : '';
      const entries = [...contents].flatMap(([name, text]) => {
        if (!name.startsWith(prefix) || name.slice(prefix.length).includes('/')) return [];
        const leaf = name.slice(prefix.length);
        return [
          {
            path: name,
            name: leaf,
            kind: 'file',
            size_bytes: Buffer.byteLength(text),
            hidden: leaf.startsWith('.'),
          },
        ];
      });
      if (!path)
        entries.unshift({
          path: 'cma',
          name: 'cma',
          kind: 'directory',
          size_bytes: 0,
          hidden: false,
        });
      return route.fulfill({ json: { path, entries } });
    }
    const text = contents.get(path)!;
    if (url.pathname.endsWith('/download'))
      return route.fulfill({ contentType: 'application/octet-stream', body: text });
    return route.fulfill({
      json: {
        path,
        size_bytes: Buffer.byteLength(text),
        sha256: digest(text),
        content_base64: Buffer.from(text).toString('base64'),
      },
    });
  });
  return { contents, writes };
}

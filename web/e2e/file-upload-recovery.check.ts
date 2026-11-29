import { createHash } from 'node:crypto';
import { test, expect, type Page } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

const directory = 'project/uploads';
const name = 'report.txt';
const path = `${directory}/${name}`;
const original = Buffer.from('Synthetic upload contents');
const replacement = Buffer.from('A different local file with the same name');

async function openFiles(page: Page) {
  await page.getByRole('button', { name: 'Show Agent computer', exact: true }).click();
  const computer = page.getByRole('complementary', { name: 'Agent computer' });
  await computer.getByRole('tab', { name: 'Files', exact: true }).click();
  return computer.getByRole('tabpanel', { name: 'Files', exact: true });
}

for (const theme of ['light', 'dark']) {
  for (const width of [390, 1600]) {
    test(`LOCAL Files recovers an unconfirmed upload at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      const committed = theme === 'dark';
      let contents: Buffer | undefined;
      const attempts: Buffer[] = [];
      let releaseResponse: () => void = () => {};
      const responseHeld = new Promise<void>((resolve) => {
        releaseResponse = resolve;
      });
      try {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
        await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), theme);
        await fixture.route(page, baseURL!);
        await page.route('**/api/v1/agents/*/files**', async (route) => {
          const request = route.request();
          if (request.method() === 'POST') {
            const body = request.postDataJSON();
            expect(body.path).toBe(path);
            expect(body.expected_sha256).toBeUndefined();
            const bytes = Buffer.from(body.content_base64, 'base64');
            attempts.push(bytes);
            if (attempts.length === 1) {
              if (committed) contents = bytes;
              await responseHeld;
              return route.abort();
            }
            if (contents)
              return route.fulfill({
                status: 409,
                json: { code: 'file_conflict', detail: 'The file changed; refresh before saving.' },
              });
            contents = bytes;
            return route.fulfill({
              json: {
                path,
                size_bytes: contents.length,
                sha256: createHash('sha256').update(contents).digest('hex'),
              },
            });
          }
          expect(request.method()).toBe('GET');
          const destination = new URL(request.url()).searchParams.get('path');
          const entries =
            destination === ''
              ? [
                  {
                    path: 'project',
                    name: 'project',
                    kind: 'directory',
                    hidden: false,
                    size_bytes: 0,
                  },
                ]
              : destination === 'project'
                ? [
                    {
                      path: directory,
                      name: 'uploads',
                      kind: 'directory',
                      hidden: false,
                      size_bytes: 0,
                    },
                  ]
                : destination === directory && contents
                  ? [{ path, name, kind: 'file', hidden: false, size_bytes: contents.length }]
                  : [];
          return route.fulfill({ json: { path: destination, entries } });
        });
        await page.goto('/agents/agt_contract');
        let files = await openFiles(page);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        await files.getByRole('button', { name: 'Sandbox root /home/', exact: true }).click();
        await files.getByRole('button', { name: 'project', exact: true }).click();
        await files.getByRole('button', { name: 'uploads', exact: true }).click();
        await expect(files.getByLabel('Current directory')).toHaveText(
          `Current directory/home/${directory}`,
        );
        await files.getByLabel('Upload files').setInputFiles({
          name,
          mimeType: 'text/plain',
          buffer: original,
        });
        await expect.poll(() => attempts.length).toBe(1);
        await page.reload();
        releaseResponse();
        files = await openFiles(page);
        const recovery = files
          .getByRole('alert')
          .filter({ hasText: 'Upload could not be confirmed' });
        await expect(recovery).toContainText(`/home/${directory}`);
        await expect(recovery).toContainText('Select the local files again');
        await expect(files.getByRole('alert')).toHaveCount(1);
        expect(attempts).toEqual([original]);
        await recovery.scrollIntoViewIfNeeded();
        await page.screenshot({
          path: info.outputPath('upload-recovery.png'),
          animations: 'disabled',
        });
        await recovery.getByRole('button', { name: 'Check destination' }).click();
        await expect(files.getByLabel('Current directory')).toHaveText(
          `Current directory/home/${directory}`,
        );
        const file = files.getByRole('button', { name, exact: true });
        if (committed) await expect(file).toBeVisible();
        else await expect(file).toHaveCount(0);
        const picker = page.waitForEvent('filechooser');
        await files.getByRole('button', { name: 'Upload', exact: true }).click();
        await (await picker).setFiles({ name, mimeType: 'text/plain', buffer: replacement });
        await expect.poll(() => attempts.length).toBe(2);
        if (committed) {
          await expect(files.getByText('The file changed; refresh before saving.')).toBeVisible();
          expect(contents).toEqual(original);
        } else {
          await expect(files.getByText('1 file uploaded.')).toBeVisible();
          await expect(file).toBeVisible();
          expect(contents).toEqual(replacement);
        }
        await expect(recovery).toHaveCount(0);
        await page.reload();
        await expect(
          (await openFiles(page)).getByText('Upload could not be confirmed'),
        ).toHaveCount(0);
        expect(attempts).toEqual([original, replacement]);
        expect(fixture.errors).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
      } finally {
        releaseResponse();
        await fixture.close(page);
      }
    });
  }
}

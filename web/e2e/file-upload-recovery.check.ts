import { createHash } from 'node:crypto';
import { test, expect, type Page } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

const directory = 'project/uploads';
const name = 'report.txt';
const path = `${directory}/${name}`;
const otherName = 'notes.txt';
const otherPath = `${directory}/${otherName}`;
const original = Buffer.from('Synthetic upload contents');
const replacement = Buffer.from('A different local file with the same name');
const otherFile = Buffer.from('An unrelated local file');

async function openFiles(page: Page) {
  await page.getByRole('button', { name: 'Show Agent files', exact: true }).click();
  const computer = page.getByRole('complementary', { name: 'Agent computer' });
  await expect(computer.getByRole('tab', { name: 'Files', exact: true })).toHaveAttribute(
    'aria-selected',
    'true',
  );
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
      const contents = new Map<string, Buffer>();
      const attempts: { path: string; bytes: Buffer }[] = [];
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
            const target = attempts.length === 1 ? otherPath : path;
            expect(body.path).toBe(target);
            expect(body.expected_sha256).toBeUndefined();
            const bytes = Buffer.from(body.content_base64, 'base64');
            attempts.push({ path: target, bytes });
            if (attempts.length === 1) {
              if (committed) contents.set(target, bytes);
              await responseHeld;
              return route.abort();
            }
            if (contents.has(target))
              return route.fulfill({
                status: 409,
                json: { code: 'file_conflict', detail: 'The file changed; refresh before saving.' },
              });
            contents.set(target, bytes);
            return route.fulfill({
              json: {
                path: target,
                size_bytes: bytes.length,
                deleted: null,
                sha256: createHash('sha256').update(bytes).digest('hex'),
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
                : destination === directory
                  ? Array.from(contents, ([path, bytes]) => ({
                      path,
                      name: path.slice(directory.length + 1),
                      kind: 'file',
                      hidden: false,
                      size_bytes: bytes.length,
                    }))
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
        expect(attempts).toEqual([{ path, bytes: original }]);
        await recovery.getByRole('button', { name: 'Check destination' }).click();
        await expect(files.getByLabel('Current directory')).toHaveText(
          `Current directory/home/${directory}`,
        );
        const file = files.getByRole('button', { name, exact: true });
        if (committed) await expect(file).toBeVisible();
        else await expect(file).toHaveCount(0);
        await files.getByLabel('Upload files').setInputFiles({
          name: otherName,
          mimeType: 'text/plain',
          buffer: otherFile,
        });
        await expect(files.getByRole('button', { name: otherName, exact: true })).toBeVisible();
        await expect(files.getByText('1 file uploaded.')).toBeVisible();
        await expect(recovery).toContainText(`/home/${directory}`);
        await recovery.scrollIntoViewIfNeeded();
        await page.screenshot({
          path: info.outputPath('upload-recovery.png'),
          animations: 'disabled',
        });
        expect(attempts).toEqual([
          { path, bytes: original },
          { path: otherPath, bytes: otherFile },
        ]);
        await page.reload();
        files = await openFiles(page);
        const restored = files
          .getByRole('alert')
          .filter({ hasText: 'Upload could not be confirmed' });
        await expect(restored).toContainText(`/home/${directory}`);
        await restored.getByRole('button', { name: 'Check destination' }).click();
        await expect(files.getByLabel('Current directory')).toHaveText(
          `Current directory/home/${directory}`,
        );
        const picker = page.waitForEvent('filechooser');
        await files.getByRole('button', { name: 'Upload', exact: true }).click();
        await (await picker).setFiles({ name, mimeType: 'text/plain', buffer: replacement });
        await expect.poll(() => attempts.length).toBe(3);
        if (committed) {
          await expect(files.getByText('The file changed; refresh before saving.')).toBeVisible();
          expect(contents.get(path)).toEqual(original);
        } else {
          await expect(files.getByText('1 file uploaded.')).toBeVisible();
          await expect(files.getByRole('button', { name, exact: true })).toBeVisible();
          expect(contents.get(path)).toEqual(replacement);
        }
        await expect(restored).toBeVisible();
        await restored.getByRole('button', { name: 'Dismiss', exact: true }).click();
        await expect(restored).toHaveCount(0);
        await page.reload();
        await expect(
          (await openFiles(page)).getByText('Upload could not be confirmed'),
        ).toHaveCount(0);
        expect(attempts).toEqual([
          { path, bytes: original },
          { path: otherPath, bytes: otherFile },
          { path, bytes: replacement },
        ]);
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

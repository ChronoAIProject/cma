import { expect, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

export const cases = [
  { id: 'research', name: 'Research a topic', fields: [['Topic', 'Synthetic research', 'topic']] },
  {
    id: 'spreadsheet',
    name: 'Analyze a spreadsheet',
    fields: [['Spreadsheet link', 'https://example.com/data.csv', 'link']],
  },
  {
    id: 'document',
    name: 'Write a document',
    fields: [
      ['Document type', 'report', 'type'],
      ['Subject', 'synthetic data', 'subject'],
      ['Audience', 'readers', 'audience'],
    ],
  },
  { id: 'website', name: 'Build a website', fields: [['Project', 'synthetic project', 'project']] },
  {
    id: 'code',
    name: 'Write code',
    fields: [
      ['Language', 'Python', 'language'],
      ['What should the code do?', 'prints [1, 2, 3]', 'behavior'],
    ],
  },
] as const;

export async function settle(page: Page) {
  await expect
    .poll(() =>
      page.locator('.frame__center').evaluate((node) => node.getBoundingClientRect().right),
    )
    .toBe(page.viewportSize()!.width);
  await page.evaluate(() => document.fonts.ready);
}
export async function fixture(page: Page, baseURL: string, supported = true) {
  const boundary = new LocalStartup();
  const writes: { body: Record<string, unknown>; key: string | undefined }[] = [];
  await boundary.route(page, baseURL);
  await page.route('**/openapi.json', async (route) => {
    await route.fulfill({
      json: {
        openapi: '3.1.0',
        info: { title: 'Synthetic', version: '1' },
        paths: {},
        'x-cma-task-templates-v1': supported,
        'x-cma-task-templates-v2': supported,
        'x-cma-website-template-v3': supported,
        components: {
          schemas: {
            AgentLifecycleCreateRequest: { properties: { initial_message: { type: 'string' } } },
          },
        },
      },
    });
  });
  await page.route('**/api/v2/ui/task-experience', (route) =>
    route.fulfill({
      json: {
        object: 'cma.ui.task_experience',
        schema_version: 1,
        account_id: 'local-owner',
        capabilities: {
          task_home_admission: true,
          desktop_enable: false,
          suggested_followup_admission: false,
          browser_takeover: false,
          replay_presentation: false,
        },
      },
    }),
  );
  await page.route('**/api/agent-manager/v1/agents', (route) => {
    writes.push({
      body: route.request().postDataJSON() as Record<string, unknown>,
      key: route.request().headers()['idempotency-key'],
    });
    return route.abort('failed');
  });
  return { boundary, writes };
}

import { createServer, type ServerResponse } from 'node:http';
import { expect, test } from '@playwright/test';
import { LocalStartup, localTime, routeAccessRequestCatalog } from './agent-startup-fixtures';

for (const theme of ['light', 'dark'] as const) {
  test(`LOCAL access outcome expires after an answer at 1440 in ${theme}`, async ({
    page,
    baseURL,
  }, info) => {
    const boundary = new LocalStartup();
    const agentId = boundary.agent.id;
    const reach = ['chrono-llm-public', 'ornn-api'];
    boundary.agent = { ...boundary.agent, status: 'working', reach };
    const prompt = 'Review the sample project.';
    const reply = 'The project review is ready.';
    const confirmation = 'Access ready. Your Agent was notified.';
    let answered = false;
    let stream: ServerResponse | undefined;
    const server = createServer((request, response) => {
      response.writeHead(200, {
        'Content-Type': 'text/event-stream',
        'Access-Control-Allow-Origin': baseURL!,
        'Access-Control-Allow-Credentials': 'true',
        'Access-Control-Allow-Headers': 'content-type, x-request-id, last-event-id',
      });
      if (request.method === 'OPTIONS') return response.end();
      response.write(': connected\n\n');
      stream = response;
    });
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    try {
      const address = server.address();
      if (!address || typeof address === 'string') throw new Error('Missing stream address.');
      const fixture = `http://127.0.0.1:${address.port}/events`;
      const route = `**/api/agent-manager/v1/agents/${agentId}/access-requests`;
      let status: 'pending' | 'succeeded' | 'failed' = 'pending';
      let requestId = 'first-access';
      const request = () => ({
        id: requestId,
        agent_id: agentId,
        status,
        services: ['api-github'],
        reason: 'Synthetic access request.',
        conversation_sequence: requestId === 'first-access' ? 2 : 3,
        ...(status === 'failed' ? { error: 'access_update_cannot_continue' } : {}),
      });
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      boundary.events = [
        { seq: 1, appended_at: localTime, kind: { type: 'turn_started', turn_sequence: 1 } },
        { seq: 2, appended_at: localTime, kind: { type: 'owner_message', content: prompt } },
      ];
      await boundary.route(page, baseURL!);
      await routeAccessRequestCatalog(page);
      await page.route(fixture, (incoming) => incoming.continue());
      await page.route('**/api/v1/agui/events*', (incoming) => incoming.continue({ url: fixture }));
      await page.route(`**/api/v1/agents/${agentId}/transcript`, (incoming) =>
        incoming.fulfill({
          json: {
            agent_id: agentId,
            through_seq: answered ? 3 : 2,
            turns: [
              {
                turn_sequence: 1,
                started_at: localTime,
                owner_message: prompt,
                agent_messages: answered ? [reply] : [],
                messages: [
                  { sequence: 2, role: 'user', content: prompt, appended_at: localTime },
                  ...(answered
                    ? [{ sequence: 3, role: 'assistant', content: reply, appended_at: localTime }]
                    : []),
                ],
                outcome: { type: 'active' },
              },
            ],
          },
        }),
      );
      await page.route(route, (incoming) => incoming.fulfill({ json: { items: [request()] } }));
      await page.route(`${route}/*/approve`, (incoming) => {
        status = requestId === 'failed-access' ? 'failed' : 'succeeded';
        return incoming.fulfill({ json: request() });
      });

      const capture = (name: string) =>
        page.screenshot({
          path: info.outputPath(`${name}-1440-${theme}.png`),
          animations: 'disabled',
        });
      const approval = page.getByRole('button', { name: 'Approve', exact: true });
      const earlier = page.getByText(prompt, { exact: true });
      const notice = page.getByText(confirmation, { exact: true });
      await page.goto(`/agents/${agentId}`);
      await approval.click();
      await expect(notice).toHaveCount(1);
      await expect.poll(() => stream !== undefined && !stream.destroyed).toBe(true);

      const originalBounds = await earlier.boundingBox();
      answered = true;
      boundary.events.push({
        seq: 3,
        appended_at: localTime,
        kind: { type: 'agent_message', content: reply },
      });
      const record = { threadId: agentId, runId: '1', messageId: 'answer', timestamp: localTime };
      stream?.write(
        [
          { type: 'TEXT_MESSAGE_START', role: 'assistant' },
          { type: 'TEXT_MESSAGE_CONTENT', delta: reply },
          { type: 'TEXT_MESSAGE_END' },
        ]
          .map((event) => `data: ${JSON.stringify({ ...record, ...event, 'cma:live': true })}\n\n`)
          .join(''),
      );
      await expect(page.getByText(reply, { exact: true })).toBeVisible();
      await capture('access-outcome-after-answer');
      await expect(notice).toHaveCount(0);
      expect(await earlier.boundingBox()).toEqual(originalBounds);

      status = 'pending';
      requestId = 'second-access';
      await approval.click();
      await expect(notice).toHaveCount(1);
      await page.reload();
      await expect(page.getByText(reply, { exact: true })).toBeVisible();
      await expect(notice).toHaveCount(0);

      status = 'pending';
      requestId = 'failed-access';
      await approval.click();
      await expect(page.getByRole('dialog', { name: 'Access update failed' })).toBeVisible();
      await expect(notice).toHaveCount(0);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    } finally {
      server.closeAllConnections();
      await new Promise<void>((resolve) => server.close(() => resolve()));
    }
  });
}

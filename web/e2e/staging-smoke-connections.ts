import type { Page, Request } from '@playwright/test';

function isPassiveAgentCheck(request: Request, agentId: string): boolean {
  try {
    const body: unknown = request.postDataJSON();
    if (!body || typeof body !== 'object' || !('target' in body) || Object.keys(body).length !== 1)
      return false;
    const { target } = body;
    return (
      !!target &&
      typeof target === 'object' &&
      'type' in target &&
      target.type === 'agent' &&
      'id' in target &&
      target.id === agentId &&
      Object.keys(target).length === 2
    );
  } catch {
    return false;
  }
}

export async function allowStagingAgentReadiness(
  page: Page,
  origin: string,
  agentPath: string,
  blocked: string[],
) {
  const detail = new URL(agentPath, origin);
  const encodedAgentId = /^\/agents\/([^/]+)$/.exec(detail.pathname)?.[1];
  if (!encodedAgentId || detail.origin !== origin || detail.search || detail.hash)
    throw new Error('Expected a same-origin Agent detail URL');
  const agentId = decodeURIComponent(encodedAgentId);
  const mainFrame = page.mainFrame();
  let protectedDocument = false;
  page.on('framenavigated', (frame) => {
    if (frame === mainFrame && frame.url() !== detail.href) protectedDocument = false;
  });

  // Playwright associates worker fetches with their owning frame. Apply the
  // worker restriction in the document response, before any page script runs.
  await page.route(
    (url) => url.href === detail.href,
    async (route) => {
      const request = route.request();
      if (
        request.method() !== 'GET' ||
        !request.isNavigationRequest() ||
        request.frame() !== mainFrame
      )
        return route.fallback();
      const response = await route.fetch({ maxRedirects: 0, timeout: 15_000 }).catch(() => null);
      if (!response || (response.status() >= 300 && response.status() < 400))
        return route.abort('blockedbyclient');
      const headers = response.headers();
      headers['content-security-policy'] = [headers['content-security-policy'], "worker-src 'none'"]
        .filter(Boolean)
        .join(', ');
      protectedDocument = response.ok();
      await route.fulfill({ response, headers });
    },
  );

  await page.route(
    (url) => url.origin === origin && url.pathname === '/auth/connections/check' && !url.search,
    async (route) => {
      const request = route.request();
      if (
        request.method() !== 'POST' ||
        request.isNavigationRequest() ||
        request.frame() !== mainFrame ||
        !protectedDocument ||
        mainFrame.url() !== detail.href ||
        !isPassiveAgentCheck(request, agentId)
      )
        return route.fallback();

      // An active handoff has separate semantics. Keep this passive POST on its original endpoint.
      const response = await route.fetch({ maxRedirects: 0, timeout: 15_000 }).catch(() => null);
      if (!response || (response.status() >= 300 && response.status() < 400)) {
        blocked.push(request.method());
        return route.abort('blockedbyclient');
      }
      await route.fulfill({ response });
    },
  );
}

import type { Page, Request } from '@playwright/test';

function isPassiveAgentCheck(request: Request): boolean {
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
      typeof target.id === 'string' &&
      target.id.length > 0 &&
      Object.keys(target).length === 2
    );
  } catch {
    return false;
  }
}

export async function allowStagingAgentReadiness(page: Page, origin: string, blocked: string[]) {
  await page.route(
    (url) => url.origin === origin && url.pathname === '/auth/connections/check' && !url.search,
    async (route) => {
      const request = route.request();
      if (
        request.method() !== 'POST' ||
        request.isNavigationRequest() ||
        request.frame() !== page.mainFrame() ||
        !isPassiveAgentCheck(request)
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

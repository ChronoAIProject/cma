import type { Page, Request } from '@playwright/test';

function isInitialViewRead(request: Request): boolean {
  try {
    return request.postDataJSON()?.selection?.refresh === false;
  } catch {
    return false;
  }
}

export async function allowStagingUsageReads(
  page: Page,
  origin: string,
  admin: boolean,
  blocked: string[],
) {
  const prefix = `/api/v1/${admin ? 'admin/' : ''}usage/metrics`;
  await page.route(
    (url) => /^\/api\/v1\/(?:admin\/)?usage\/metrics\//.test(url.pathname),
    async (route) => {
      const request = route.request();
      const url = new URL(request.url());
      if (url.origin !== origin) return route.fallback();
      const block = async () => {
        blocked.push(request.method());
        await route.abort('blockedbyclient');
      };
      // The dashboard warms another range in the background. This legacy GET
      // could also enqueue a job, so report it unavailable locally.
      if (/^\/api\/v1\/(?:admin\/)?usage\/metrics\/view\/?$/.test(url.pathname)) {
        const refresh = url.searchParams.getAll('refresh');
        if (
          request.method() === 'GET' &&
          !request.isNavigationRequest() &&
          request.frame() === page.mainFrame() &&
          url.pathname === `${prefix}/view` &&
          refresh.length === 1 &&
          refresh[0] === 'false'
        )
          return route.fulfill({
            status: 501,
            json: { code: 'report_view_disabled' },
          });
        return block();
      }
      if (
        request.method() !== 'POST' ||
        request.isNavigationRequest() ||
        request.frame() !== page.mainFrame() ||
        url.search
      )
        return route.fallback();

      if (!url.pathname.startsWith(`${prefix}/initial/`)) return route.fallback();
      const path = url.pathname.slice(prefix.length);
      const allowed =
        path === '/initial/view'
          ? isInitialViewRead(request)
          : /^\/initial\/reports\/umr_[a-f0-9]{32}$/.test(path);
      if (!allowed) return route.fallback();

      // Page load may enqueue its report. Prevent redirects from sending this POST elsewhere.
      const response = await route.fetch({ maxRedirects: 0, timeout: 15_000 }).catch(() => null);
      if (!response || (response.status() >= 300 && response.status() < 400)) return block();
      await route.fulfill({ response });
    },
  );
}

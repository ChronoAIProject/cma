import { expect, type Page } from '@playwright/test';

export async function expectRouteSurface(
  page: Page,
  expected: {
    readonly path: string;
    readonly title: string | RegExp;
    readonly mainId: string;
    readonly current?: { readonly name: string; readonly role: 'link' | 'treeitem' };
  },
) {
  await expect(page).toHaveURL((url) => url.pathname + url.search + url.hash === expected.path);
  await expect(page).toHaveTitle(expected.title);
  const main = page.getByRole('main');
  await expect(main).toHaveCount(1);
  await expect(main).toHaveAttribute('id', expected.mainId);
  if (expected.current)
    await expect(
      page
        .getByRole('complementary', { name: 'Application navigation' })
        .getByRole(expected.current.role, { name: expected.current.name, exact: true }),
    ).toHaveAttribute('aria-current', 'page');
  return {
    main,
    skip: page.getByRole('link', { name: 'Skip to main content' }),
  };
}

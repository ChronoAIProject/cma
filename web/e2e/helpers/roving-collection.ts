import { expect, type Locator } from '@playwright/test';

export async function expectSingleTreeEntry(tree: Locator, count: number) {
  const rows = tree.getByRole('treeitem');
  await expect(rows).toHaveCount(count);
  await expect(tree.locator('[role="treeitem"][tabindex="0"]')).toHaveCount(count ? 1 : 0);
  await expect(
    tree
      .getByRole('button', { name: /^Options for /, includeHidden: true })
      .locator('xpath=self::*[not(@tabindex="-1")]'),
  ).toHaveCount(0);
  await expect(tree).toHaveAttribute('tabindex', count ? '-1' : '0');
}

export async function activeOption(field: Locator) {
  return field.evaluate((input) => {
    const id = input.getAttribute('aria-activedescendant');
    return id === null ? null : input.ownerDocument.getElementById(id)?.getAttribute('role');
  });
}

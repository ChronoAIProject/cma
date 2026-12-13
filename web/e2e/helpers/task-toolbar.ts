import { expect, type Locator, type Page } from '@playwright/test';

export async function expectTaskToolbarFits(page: Page, minimumControls = 3) {
  const footer = page.locator('.task-home__footer');
  const controls = footer.getByRole('button');
  await expect.poll(() => controls.count()).toBeGreaterThanOrEqual(minimumControls);
  const geometry = await footer.evaluate((node) => {
    const composer = node.closest('.task-home__composer')!;
    const surface = node.closest('.console__surface')!;
    const models = Array.from(composer.querySelectorAll('.task-home__model')).filter(
      (element) => element.getClientRects().length > 0,
    );
    const model = models[0]!;
    const start = node.querySelector('[aria-label="Start task"]')!;
    const input = composer.querySelector('.task-home__input')!;
    const help = node.closest('[data-task-home]')!.querySelector('.task-help-link')!;
    const rect = (element: Element): DOMRectReadOnly => element.getBoundingClientRect().toJSON();
    surface.scrollTop += Math.max(
      0,
      rect(node).bottom + 6 - Math.min(innerHeight, rect(surface).bottom),
    );
    const range = (element: Element) => ({
      scrollWidth: element.scrollWidth,
      clientWidth: element.clientWidth,
      left: element.scrollLeft,
    });
    return {
      footer: rect(node),
      composer: rect(composer),
      surface: rect(surface),
      scrollTop: surface.scrollTop,
      model: rect(model),
      modelCount: models.length,
      modelInline: rect(model).top >= rect(node).top,
      submitGroup: rect(start.parentElement!),
      modelTextX: rect(model).x + parseFloat(getComputedStyle(model).paddingLeft),
      help: rect(help),
      inputX: rect(input).x + parseFloat(getComputedStyle(input).paddingLeft),
      viewport: { left: 0, right: innerWidth, top: 0, bottom: innerHeight },
      ranges: [node, composer, surface, document.documentElement].map(range),
      modelStyle: {
        fontSize: getComputedStyle(model).fontSize,
        lineHeight: getComputedStyle(model).lineHeight,
      },
      buttons: [...node.querySelectorAll('button')].map((button) => ({
        name: button.getAttribute('aria-label') ?? button.textContent ?? 'Toolbar control',
        container: rect(button.closest('.task-home__repo-details') ?? node),
        ...rect(button),
      })),
    };
  });
  const compact = geometry.footer.width < 640;
  const center = geometry.footer.top + geometry.footer.height / 2;
  expect(geometry.footer.height).toBe(compact ? 44 : 40);
  expect(geometry.modelCount).toBe(1);
  expect(geometry.modelInline).toBe(!compact);
  if (compact) {
    expect(geometry.footer.top - geometry.model.bottom).toBe(12);
    expect(geometry.modelTextX).toBe(geometry.inputX);
  } else {
    expect(geometry.model.top + geometry.model.height / 2).toBe(center);
    expect(geometry.model.right).toBeLessThanOrEqual(geometry.submitGroup.left);
    for (const button of geometry.buttons.slice(0, -1)) {
      expect(button.right, button.name).toBeLessThanOrEqual(geometry.model.left);
    }
  }
  expect(geometry.modelStyle).toEqual({ fontSize: '13px', lineHeight: '20px' });
  for (const { scrollWidth, clientWidth, left } of geometry.ranges) {
    expect(scrollWidth).toBe(clientWidth);
    expect(left).toBe(0);
  }
  for (const [index, button] of geometry.buttons.entries()) {
    expect(button.width, button.name).toBeGreaterThanOrEqual(compact ? 44 : 36);
    expect(button.height, button.name).toBeGreaterThanOrEqual(compact ? 44 : 36);
    expect(Math.abs(button.top + button.height / 2 - center), button.name).toBeLessThanOrEqual(1);
    for (const container of [
      button.container,
      geometry.footer,
      geometry.composer,
      geometry.surface,
      geometry.viewport,
    ]) {
      expect(button.left, button.name).toBeGreaterThanOrEqual(container.left);
      expect(button.right, button.name).toBeLessThanOrEqual(container.right);
      expect(button.top, button.name).toBeGreaterThanOrEqual(container.top);
      expect(button.bottom, button.name).toBeLessThanOrEqual(container.bottom);
    }
    for (const other of geometry.buttons.slice(index + 1)) {
      expect(
        button.right <= other.left || other.right <= button.left,
        `${button.name} overlaps ${other.name}`,
      ).toBe(true);
    }
  }
  return geometry;
}

export async function expectTaskToolbarFocusClearance(control: Locator) {
  await expect(control).toBeFocused();
  const geometry = await control.evaluate((button) => {
    const footer = button.closest('.task-home__footer')!;
    const model = footer.querySelector('.task-home__model')!;
    const buttonTop = button.getBoundingClientRect().top;
    const labelBottom = model.getBoundingClientRect().bottom;
    const shadow = getComputedStyle(button).boxShadow;
    const topOutset = Math.max(
      0,
      ...shadow
        .replace(/\w+\([^)]*\)/g, '')
        .split(',')
        .filter((layer) => !layer.includes('inset'))
        .map((layer) => {
          const [, offsetY = 0, blur = 0, spread = 0] =
            layer.match(/-?[\d.]+px/g)?.map(parseFloat) ?? [];
          return spread + blur - offsetY;
        }),
    );
    return {
      labelBottom,
      rowTop: footer.getBoundingClientRect().top,
      rowWidth: footer.getBoundingClientRect().width,
      buttonTop,
      shadow,
      topOutset,
      clearance: buttonTop - topOutset - labelBottom,
      focusVisible: button.matches(':focus-visible'),
    };
  });
  expect(geometry.focusVisible).toBe(true);
  expect(geometry.topOutset).toBeGreaterThan(0);
  if (geometry.rowWidth < 640) expect(geometry.clearance).toBeGreaterThanOrEqual(6);
  return geometry;
}

export async function expectRepositoryTooltip(page: Page, name: string, ref: string) {
  const edit = page.getByRole('button', { name, exact: true });
  const refLabel = page.locator('.task-home__ref > span');
  await expect(edit).toHaveAccessibleDescription(ref);
  for (const [label, value, minimum] of [
    [edit.locator('span').last(), name, 48],
    [refLabel, ref, 32],
  ] as const) {
    await expect(label).toHaveText(value);
    await expect(label).toHaveCSS('text-overflow', 'ellipsis');
    await expect(label).toHaveCSS('white-space', 'nowrap');
    const dimensions = await label.evaluate((node) => ({
      width: node.getBoundingClientRect().width,
      overflow: node.scrollWidth > node.clientWidth,
    }));
    expect(dimensions.width).toBeGreaterThanOrEqual(minimum);
    if (page.viewportSize()!.width <= 600) expect(dimensions.overflow).toBe(true);
  }
  const row = page.locator('.task-home__footer');
  const before = await row.boundingBox();
  const tip = page.getByRole('tooltip').filter({ hasText: name });
  await expect(tip).toBeVisible();
  await expect(tip).toContainText(ref);
  await expect(edit).toHaveAccessibleDescription(ref);
  const visualRing = await edit.evaluate((node) => {
    const box = node.getBoundingClientRect();
    const visible = node.matches(':focus-visible') && getComputedStyle(node).boxShadow !== 'none';
    for (let parent = node.parentElement; parent; parent = parent.parentElement) {
      const style = getComputedStyle(parent);
      const clip = parent.getBoundingClientRect();
      if (style.overflowX !== 'visible' && (box.left - 4 < clip.left || box.right + 4 > clip.right))
        return false;
      if (style.overflowY !== 'visible' && (box.top - 4 < clip.top || box.bottom + 4 > clip.bottom))
        return false;
    }
    return visible;
  });
  expect(visualRing).toBe(true);
  await page.keyboard.press('Escape');
  await expect(tip).toBeHidden();
  await expect(edit).toBeFocused();
  await edit.hover();
  await expect(tip).toBeVisible();
  await tip.hover();
  await expect(tip).toBeVisible();
  await expect(edit).toHaveAccessibleDescription(ref);
  expect(await row.boundingBox()).toEqual(before);
  await page.keyboard.press('Escape');
  await expect(tip).toBeHidden();
}

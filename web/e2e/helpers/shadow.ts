import { expect, type Locator } from '@playwright/test';

/** One layer as browsers compute it: a color, two offsets, blur, spread and perhaps `inset`. */
const layerForm =
  /^((?:rgba?|color|(?:ok)?(?:lab|lch))\([^()]*\))((?: -?[\d.]+(?:e-?\d+)?px){4})(?: inset)?$/;
/** An alpha of zero, as in `rgba(0, 0, 0, 0)` or `color(srgb 1 0 0 / 0)`. */
const transparent = /^(?:rgba\(.*,|[a-z-]+\(.*\/) ?0(?:\.0+)?%?\)$/;

/**
 * The layers of a computed `box-shadow` that can be seen. Tailwind adds empty ones, so two equal
 * shadows can be written differently.
 */
export function paintedLayers(shadow: string): string[] {
  if (shadow === 'none') return [];
  return shadow.split(/, (?![^(]*\))/).filter((layer) => {
    const [, color, lengths] = layerForm.exec(layer) ?? [];
    if (!color || !lengths) throw new Error(`Not a computed shadow: ${layer}`);
    return !transparent.test(color) && lengths.trim().split(' ').some(Number.parseFloat);
  });
}

/**
 * Whether anything of a computed `box-shadow` can be seen. Tailwind writes no shadow as five
 * empty layers, so a comparison with `none` proves neither that a shadow is there nor that it
 * is missing.
 */
export const paintsShadow = (shadow: string) => paintedLayers(shadow).length > 0;

const painted = (target: Locator) =>
  expect.poll(async () =>
    paintsShadow(await target.evaluate((element) => getComputedStyle(element).boxShadow)),
  );

export const expectShadow = (target: Locator) => painted(target).toBe(true);
export const expectNoShadow = (target: Locator) => painted(target).toBe(false);

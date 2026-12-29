// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { paintsShadow } from './helpers/shadow';

const empty = 'rgba(0, 0, 0, 0) 0px 0px 0px 0px';
const layers = (...all: string[]) => all.join(', ');

describe('a computed shadow', () => {
  it.each([
    ['none', 'none'],
    ['the five empty layers of Tailwind', layers(empty, empty, empty, empty, empty)],
    // Browsers compute color-mix(in srgb, red 0%, transparent) to the first form.
    ['a transparent color from color-mix', 'color(srgb 0 0 0 / 0) 0px 0px 0px 4px'],
    ['a transparent color from color-mix in oklab', 'oklab(0 0 0 / 0) 0px 2px 8px 0px'],
    ['a color without any extent', 'rgb(8, 99, 67) 0px 0px 0px 0px inset'],
  ])('is not painted: %s', (_, shadow) => {
    expect(paintsShadow(shadow)).toBe(false);
  });

  it.each([
    [
      'one visible layer among empty ones',
      layers(empty, empty, 'rgba(0, 0, 0, 0.1) 0px 1px 2px 0px', empty, empty),
    ],
    ['a ring of 2 px', 'rgb(8, 99, 67) 0px 0px 0px 2px'],
    ['only an offset', 'rgb(8, 99, 67) -3px 0px 0px 0px'],
    ['only a blur', 'rgb(8, 99, 67) 0px 0px 0.5px 0px'],
    ['a line inside', 'rgb(8, 99, 67) 0px 0px 0px 1px inset'],
    ['a faint color', 'rgba(0, 0, 0, 0.04) 0px 0px 0px 1px'],
    ['a faint color from color-mix', 'color(srgb 0.03 0.4 0.26 / 0.08) 0px 0px 0px 3px'],
    ['a color without alpha that ends in 0', 'color(srgb 1 0 0) 0px 0px 0px 1px'],
    ['black', 'rgb(0, 0, 0) 0px 0px 0px 1px'],
  ])('is painted: %s', (_, shadow) => {
    expect(paintsShadow(shadow)).toBe(true);
  });

  it.each(['', 'inherit', '0 0 0 2px red', 'color-mix(in srgb, red, blue) 0px 0px 0px 2px'])(
    'refuses what no browser computes: %s',
    (shadow) => {
      expect(() => paintsShadow(shadow)).toThrow('Not a computed shadow');
    },
  );
});

import lockupDark from './lockup-dark.svg?no-inline';
import lockupLight from './lockup-light.svg?no-inline';
import markDark from './mark-dark.svg?no-inline';
import markLight from './mark-light.svg?no-inline';

function landingView(source: string) {
  // Give the cropped view its own cache key so it can coexist with the shell lockup.
  const separator = source.includes('?') ? '&' : '?';
  return `${source}${separator}view=landing#landing`;
}

export const pixelBrand = {
  lockup: { light: lockupLight, dark: lockupDark, width: 128, height: 40 },
  landingLockup: {
    light: landingView(lockupLight),
    dark: landingView(lockupDark),
    width: 276,
    height: 67,
  },
  mark: { light: markLight, dark: markDark, width: 40, height: 40 },
} as const;

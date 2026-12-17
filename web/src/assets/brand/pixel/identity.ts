import lockupDark from './lockup-dark.svg?no-inline';
import lockupLight from './lockup-light.svg?no-inline';
import markDark from './mark-dark.svg?no-inline';
import markLight from './mark-light.svg?no-inline';

import landingLockupLight from './landing/lockup-light.png?no-inline';
import landingLockupDark from './landing/lockup-dark.png?no-inline';

export const pixelBrand = {
  lockup: { light: lockupLight, dark: lockupDark, width: 128, height: 40 },
  landingLockup: {
    light: landingLockupLight,
    dark: landingLockupDark,
    width: 276,
    height: 67,
  },
  mark: { light: markLight, dark: markDark, width: 40, height: 40 },
} as const;

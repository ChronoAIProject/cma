import readyLightStrip from './ready-light-strip.png?no-inline';
import readyLightPoster from './ready-light-poster.png?no-inline';
import readyDarkStrip from './ready-dark-strip.png?no-inline';
import readyDarkPoster from './ready-dark-poster.png?no-inline';
import ideaLightStrip from './idea-light-strip.png?no-inline';
import ideaLightPoster from './idea-light-poster.png?no-inline';
import ideaDarkStrip from './idea-dark-strip.png?no-inline';
import ideaDarkPoster from './idea-dark-poster.png?no-inline';
import workingLightStrip from './working-light-strip.png?no-inline';
import workingLightPoster from './working-light-poster.png?no-inline';
import workingDarkStrip from './working-dark-strip.png?no-inline';
import workingDarkPoster from './working-dark-poster.png?no-inline';
import loveLightStrip from './love-light-strip.png?no-inline';
import loveLightPoster from './love-light-poster.png?no-inline';
import loveDarkStrip from './love-dark-strip.png?no-inline';
import loveDarkPoster from './love-dark-poster.png?no-inline';

const sixFrames = [180, 180, 180, 180, 180, 180];

export const landingMascotAssets = {
  ready: {
    frameDurationsMs: [1300, 156, 156, 156, 624, 208],
    phaseMs: 0,
    light: { sprite: readyLightStrip, poster: readyLightPoster },
    dark: { sprite: readyDarkStrip, poster: readyDarkPoster },
  },
  idea: {
    frameDurationsMs: sixFrames,
    phaseMs: 360,
    light: { sprite: ideaLightStrip, poster: ideaLightPoster },
    dark: { sprite: ideaDarkStrip, poster: ideaDarkPoster },
  },
  working: {
    frameDurationsMs: [100, 70, 110, 70, 100, 120, 170],
    phaseMs: 0,
    light: { sprite: workingLightStrip, poster: workingLightPoster },
    dark: { sprite: workingDarkStrip, poster: workingDarkPoster },
  },
  love: {
    frameDurationsMs: sixFrames,
    phaseMs: 540,
    light: { sprite: loveLightStrip, poster: loveLightPoster },
    dark: { sprite: loveDarkStrip, poster: loveDarkPoster },
  },
} as const;

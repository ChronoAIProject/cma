import { browserProjects } from './browser-projects';

export function operationsReviewProjects() {
  return browserProjects().flatMap((browser) =>
    ([390, 1600] as const).flatMap((width) =>
      (['light', 'dark'] as const).map((colorScheme) => ({
        name: `${browser.name}-${width}-${colorScheme}`,
        use: {
          ...browser.use,
          viewport: { width, height: width === 390 ? 844 : 1000 },
          colorScheme,
          reducedMotion: 'reduce' as const,
        },
      })),
    ),
  );
}

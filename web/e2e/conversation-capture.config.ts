import { defineConfig } from '@playwright/test';
import base from './agent-v2.config';

const viewports = [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
];

export default defineConfig({
  ...base,
  projects: (base.projects ?? []).flatMap((browser) =>
    viewports.flatMap((viewport) =>
      (['light', 'dark'] as const).map((theme) => ({
        name: `${browser.name}-${viewport.width}-${theme}`,
        use: {
          ...browser.use,
          viewport,
          colorScheme: theme,
          deviceScaleFactor: 1,
          video: { mode: 'on' as const, size: viewport },
        },
      })),
    ),
  ),
  testMatch: 'conversation-capture.check.ts',
  timeout: 60_000,
  workers: 2,
  reporter: [
    ['list'],
    ['json', { outputFile: process.env.CMA_AGENT_V2_OUTPUT_DIR + '/results.json' }],
  ],
  use: { ...base.use, trace: 'off' },
});

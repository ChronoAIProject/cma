import { fileURLToPath, URL } from 'node:url';
import { defineConfig, mergeConfig } from 'vite';
import application from '../vite.config.ts';

// The app routes and the standalone query fixture share one compiled preview.
export default defineConfig((env) =>
  mergeConfig(application(env), {
    build: {
      rollupOptions: {
        input: [
          fileURLToPath(new URL('../index.html', import.meta.url)),
          fileURLToPath(new URL('./authorized-query.fixture.html', import.meta.url)),
        ],
      },
    },
  }),
);

import type { Plugin } from 'vite';

export function componentCatalogue(): Plugin {
  return {
    name: 'cma-component-catalogue',
    apply: 'serve',
    configureServer(server) {
      server.middlewares.use((request, _response, next) => {
        const path = request.url?.split('?')[0];
        if (
          (request.method === 'GET' || request.method === 'HEAD') &&
          (path === '/_dev/components' || path === '/_dev/components/')
        ) {
          // Let Vite's HTML middleware add its client and the React refresh preamble.
          request.url = '/src/dev-catalogue/index.html';
        }
        next();
      });
    },
  };
}

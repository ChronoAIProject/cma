import { StrictMode, type ReactNode } from 'react';
import { flushSync } from 'react-dom';
import { createRoot } from 'react-dom/client';
import { createReadRuntime, bindAuthRuntime } from './data/readRuntime';
import { ReadRuntimeProvider } from './data/QueryIdentityProvider';
import { AuthContextProvider } from './auth/context';
import { createNyxidAuthProvider } from './auth/nyxid';
import { startAppearance } from './theme/appearance';
import { startTextSize } from './theme/textSize';
import { prepareHistoryDocument } from './routing/historyDocument';
import { parseRoute } from './routing/routes';
import { startAgentReads } from './data/agentStartupReads';
import type { User } from './auth/types';

/*
 * Before the first render, so the page never paints in the wrong theme and
 * corrects itself a frame later.
 */
startAppearance();
startTextSize();

const container = document.getElementById('root');
if (!container) {
  throw new Error('root element missing');
}

/*
 * The concrete provider is chosen here and nowhere else, which is what made
 * replacing the mock with the real adapter a one-line change. The mock remains
 * for tests.
 */
if (prepareHistoryDocument()) {
  const initialRoute = parseRoute(window.location.pathname);
  const initialPath = window.location.pathname;
  const startReads = (user: User, signal: AbortSignal) => {
    if (
      initialRoute.kind === 'agent' &&
      !user.visitor &&
      window.location.pathname === initialPath
    ) {
      startAgentReads(initialRoute.agentId, user.id, signal);
    }
  };
  const identityProvider = createNyxidAuthProvider();
  const runtime = createReadRuntime();
  bindAuthRuntime(identityProvider, runtime);
  const root = createRoot(container, {
    onUncaughtError(error) {
      window.cmaReportFatal?.('react_error');
      console.error(error);
    },
    onCaughtError(error) {
      window.cmaReportFatal?.('react_error');
      console.error(error);
    },
  });
  const render = (children: ReactNode) =>
    root.render(
      <StrictMode>
        <ReadRuntimeProvider runtime={runtime}>
          <AuthContextProvider provider={identityProvider} onInitialAccount={startReads}>
            {children}
          </AuthContextProvider>
        </ReadRuntimeProvider>
      </StrictMode>,
    );

  // Mount once so the same account observer can run while the application loads.
  const startup = document.getElementById('cma-startup');
  flushSync(() => render(null));
  if (initialRoute.kind === 'agent') {
    const route = document.querySelector<HTMLMetaElement>('meta[name="cma-agent-route-module"]');
    if (route) {
      const href = new URL(route.content, document.baseURI).href;
      const preloads = document.head.querySelectorAll<HTMLLinkElement>('link[rel="modulepreload"]');
      // The startup document can already have preloaded the direct route.
      if (!Array.from(preloads).some((preload) => preload.href === href)) {
        const preload = document.createElement('link');
        preload.rel = 'modulepreload';
        preload.crossOrigin = 'anonymous';
        preload.href = href;
        document.head.append(preload);
      }
    }
  }
  void import('./application')
    .then(({ createApplication }) => {
      const application = createApplication(identityProvider, initialRoute.kind === 'agent');
      if (startup && document.documentElement.hasAttribute('data-cma-startup')) {
        flushSync(() => render(application));
        startup.remove();
      } else {
        render(application);
      }
    })
    .catch((error) => {
      document.dispatchEvent(new Event('cma:application-load-failed'));
      window.cmaReportFatal?.('chunk_error');
      console.error(error);
    });
}

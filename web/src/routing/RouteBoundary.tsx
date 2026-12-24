import { focusTarget } from '../ui/focus';
import { AsyncStatus } from '../ui/AsyncStatus';
import {
  Component,
  Fragment,
  Suspense,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  type ReactNode,
  useState,
  type RefObject,
} from 'react';
import { RouteQueryReset } from '../data/RouteQueryReset';
import { Button } from '../ui/Button';
import { canRecoverFocusWithin, isFocusAvailable } from '../ui/plate';
import { CMA_DOCUMENT_TITLE, DocumentTitleScope } from '../ui/useDocumentTitle';
import { RouteModuleLoadError } from './lazyRoute';
import { RouteNavigationContext } from './RouteNavigation';
import { routeLoadingLabel } from './routePresentation';
import { routePath, type AppRoute } from './routes';
import { table } from './table';

const headingSelector = 'h1, [role="heading"][aria-level="1"]';

export function RouteLoading({ label }: { readonly label: string }) {
  return (
    <AsyncStatus as="section" live="polite" className="console__empty">
      {label}
    </AsyncStatus>
  );
}

type RouteErrorProps = {
  readonly children: ReactNode;
  readonly routeKey: string;
  readonly onRetry: () => void;
  readonly visible: boolean;
};

type RouteErrorState = {
  failure: 'module' | 'render' | null;
  routeKey: string;
  attempt: number;
};

class RouteRenderError extends Component<RouteErrorProps, RouteErrorState> {
  state: RouteErrorState = {
    failure: null,
    routeKey: this.props.routeKey,
    attempt: 0,
  };

  static getDerivedStateFromProps(props: RouteErrorProps, state: RouteErrorState) {
    return props.routeKey === state.routeKey ? null : { failure: null, routeKey: props.routeKey };
  }

  static getDerivedStateFromError(error: unknown): Pick<RouteErrorState, 'failure'> {
    return { failure: error instanceof RouteModuleLoadError ? 'module' : 'render' };
  }

  componentDidCatch() {
    // React's error handler receives the original exception. The route diagnostic
    // and the fallback omit route parameters and error payloads.
    console.warn(
      this.state.failure === 'module'
        ? 'A route module failed to load.'
        : 'A route failed to render.',
    );
  }

  render() {
    if (!this.state.failure) {
      return <Fragment key={this.state.attempt}>{this.props.children}</Fragment>;
    }
    if (!this.props.visible) return null;
    const reload = this.state.failure === 'module';
    return (
      <section className="console__empty" data-route-error>
        <h1>This page couldn’t open</h1>
        <Button
          variant="outline"
          onClick={() => {
            // A new document gives a rejected import a fresh browser module map.
            if (reload) {
              window.location.reload();
              return;
            }
            this.props.onRetry();
            this.setState(({ attempt }) => ({ failure: null, attempt: attempt + 1 }));
          }}
        >
          {reload ? 'Reload page' : 'Retry'}
        </Button>
      </section>
    );
  }
}

function RouteArrival({
  title,
  active,
  focus,
  managesTitle,
  ready,
  attempt,
}: {
  readonly title: string;
  readonly active: boolean;
  readonly focus: boolean;
  readonly managesTitle: boolean;
  readonly ready: RefObject<HTMLTemplateElement | null>;
  readonly attempt: number;
}) {
  const marker = useRef<HTMLTemplateElement>(null);
  const navigation = useContext(RouteNavigationContext);
  const committed = useRef<typeof navigation>(undefined);
  const completed = useRef<{ sequence: number; attempt: number }>(null);
  useLayoutEffect(() => {
    committed.current = active ? navigation : undefined;
    return () => {
      committed.current = undefined;
    };
  }, [active, navigation]);
  useEffect(() => {
    const root = marker.current?.parentElement;
    if (
      !active ||
      !root ||
      !navigation ||
      navigation.withdrawn ||
      (completed.current?.sequence === navigation.sequence && completed.current.attempt === attempt)
    )
      return;
    const { announce, sequence, restoreFocus, capturePublication } = navigation;
    const publication = capturePublication();
    const initialFocus = document.activeElement;
    let focusMoved = false;
    const recordFocus = (event: FocusEvent) => {
      if (event.target !== initialFocus && event.target !== document.body) focusMoved = true;
    };

    const arrive = () => {
      if (committed.current !== navigation || (publication && !publication.allowed())) return true;
      const error = root.querySelector('[data-route-error]');
      if ((!ready.current || ready.current.style.display === 'none') && !error) return false;
      const heading = focus
        ? Array.from(root.querySelectorAll<HTMLElement>(headingSelector)).find(
            (node) =>
              isFocusAvailable(node) && !node.closest('[role="dialog"], [aria-busy="true"]'),
          )
        : undefined;
      if (!heading && focus) return false;
      const name =
        heading?.getAttribute('aria-label')?.trim() || heading?.textContent?.trim() || title;
      completed.current = { sequence, attempt };
      if (managesTitle && !error) document.title = `${name} · CMA`;
      if (sequence > 0 || attempt > 0) {
        if (!error) announce(sequence, name, publication);
        if (
          heading &&
          focus &&
          !restoreFocus &&
          !focusMoved &&
          canRecoverFocusWithin(heading) &&
          (document.activeElement === initialFocus || document.activeElement === document.body) &&
          (document.activeElement === document.body ||
            !root.contains(document.activeElement) ||
            document.activeElement?.matches('a[href]') ||
            document.activeElement === heading)
        ) {
          if (!heading.hasAttribute('tabindex')) heading.tabIndex = -1;
          focusTarget(heading, { preventScroll: true });
        }
      }
      return true;
    };

    if (arrive()) return;
    document.addEventListener('focusin', recordFocus);
    const observer = new MutationObserver(() => {
      if (arrive()) {
        observer.disconnect();
        document.removeEventListener('focusin', recordFocus);
      }
    });
    observer.observe(root, {
      childList: true,
      subtree: true,
      characterData: true,
      attributes: true,
      attributeFilter: ['hidden', 'inert', 'aria-label', 'aria-busy', 'style'],
    });
    return () => {
      document.removeEventListener('focusin', recordFocus);
      observer.disconnect();
    };
  }, [active, attempt, focus, managesTitle, navigation, ready, title]);
  return <template ref={marker} />;
}

export function RouteContentBoundary({
  resetKey,
  fallback,
  onRetry,
  visible = true,
  children,
}: {
  readonly resetKey: string;
  readonly fallback: ReactNode;
  readonly onRetry?: () => void;
  readonly visible?: boolean;
  readonly children: ReactNode;
}) {
  return (
    <RouteQueryReset>
      {({ reset }) => (
        <RouteRenderError
          routeKey={resetKey}
          visible={visible}
          onRetry={() => {
            reset();
            onRetry?.();
          }}
        >
          <Suspense fallback={fallback}>{children}</Suspense>
        </RouteRenderError>
      )}
    </RouteQueryReset>
  );
}

export function RouteBoundary({
  route,
  children,
  fallback,
  focus = true,
  managesTitle = true,
  observeArrival = true,
  title = table[route.kind].title,
  withdrawnTitle = `${table[route.kind].title} unavailable`,
}: {
  readonly route: AppRoute;
  readonly children: ReactNode;
  readonly fallback?: ReactNode;
  readonly focus?: boolean;
  /** Use 'initial' when the content owns the title after it mounts. */
  readonly managesTitle?: boolean | 'initial';
  readonly observeArrival?: boolean;
  readonly title?: string;
  readonly withdrawnTitle?: string;
}) {
  const navigation = useContext(RouteNavigationContext);
  const ready = useRef<HTMLTemplateElement>(null);
  const [attempt, setAttempt] = useState(0);
  const routeKey = routePath(route);
  const committed = navigation?.path === routeKey;
  const active = observeArrival && committed;
  const withdrawn = active && navigation?.withdrawn;
  useLayoutEffect(() => {
    if (withdrawn) document.title = `${withdrawnTitle} · CMA`;
    else if (active && managesTitle)
      document.title = route.kind === 'home' ? CMA_DOCUMENT_TITLE : `${title} · CMA`;
  }, [active, managesTitle, route.kind, routeKey, title, withdrawn, withdrawnTitle]);

  return (
    <>
      <RouteContentBoundary
        resetKey={routeKey}
        fallback={fallback ?? <RouteLoading label={routeLoadingLabel(route)} />}
        onRetry={() => setAttempt((count) => count + 1)}
      >
        <DocumentTitleScope
          visible={!navigation || (!withdrawn && managesTitle !== true && committed)}
        >
          {children}
        </DocumentTitleScope>
        <template ref={ready} />
      </RouteContentBoundary>
      <RouteArrival
        active={active}
        attempt={attempt}
        title={title}
        focus={focus}
        managesTitle={managesTitle === true}
        ready={ready}
      />
    </>
  );
}

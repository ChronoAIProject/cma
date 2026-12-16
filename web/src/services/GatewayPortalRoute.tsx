import { useEffect, useState, type ComponentProps } from 'react';
import { useAccessGate } from '../auth/useAccessGate';
import { RouteContentBoundary } from '../routing/RouteBoundary';
import { RouteModuleLoadError } from '../routing/lazyRoute';
import { routePath } from '../routing/routes';
import { ShellLoading } from '../ui/Skeleton';
import { ServiceBody } from './ServiceBody';

type Portal = typeof import('./EventGatewayPortal').EventGatewayPortal;
type PortalLoad = { readonly Portal: Portal } | { readonly error: RouteModuleLoadError };

let portalLoad: Promise<PortalLoad> | undefined;
let preparedPortal: PortalLoad | undefined;
function loadPortal(): Promise<PortalLoad> {
  return (portalLoad ??= import('./EventGatewayPortal')
    .then(
      ({ EventGatewayPortal }) => ({ Portal: EventGatewayPortal }),
      (cause: unknown) => ({ error: new RouteModuleLoadError(cause) }),
    )
    .then((loaded) => {
      preparedPortal = loaded;
      return loaded;
    }));
}

export const gatewayPortalModule = {
  preload: () => {
    void loadPortal();
  },
  isLoaded: () => preparedPortal !== undefined && 'Portal' in preparedPortal,
};

export function GatewayPortalRoute({
  ownerGeneration,
  ...props
}: ComponentProps<Portal> & {
  readonly ownerGeneration: number;
}) {
  const checkingIdentity = useAccessGate().state === 'checking';
  // Navigation intent may have resolved the code before this route mounts.
  const [module, setModule] = useState<PortalLoad | undefined>(() => preparedPortal);
  useEffect(() => {
    let current = true;
    void loadPortal().then((loaded) => {
      if (current) setModule(loaded);
    });
    return () => {
      current = false;
    };
  }, []);

  const loading = (
    <ServiceBody visible={props.visible}>
      <main className="service-page" data-layout="workspace">
        <ShellLoading label={checkingIdentity ? 'Signing you in' : 'Loading Event Gateway'} />
      </main>
    </ServiceBody>
  );
  // Start loading code during identity verification. An ordinary loading view
  // lets the portal commit immediately when both are ready, without a
  // Suspense retry delaying the start of the Gateway session check.
  if (checkingIdentity || !module) return loading;
  return (
    <RouteContentBoundary
      resetKey={routePath(props.route)}
      visible={props.visible}
      fallback={loading}
    >
      {'error' in module ? (
        <FailedPortal error={module.error} />
      ) : (
        <module.Portal key={ownerGeneration} {...props} />
      )}
    </RouteContentBoundary>
  );
}

function FailedPortal({ error }: { readonly error: RouteModuleLoadError }): never {
  throw error;
}

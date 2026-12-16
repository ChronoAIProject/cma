import { RouteModuleLoadError } from '../routing/lazyRoute';

type Portal = typeof import('./EventGatewayPortal').EventGatewayPortal;
type PortalLoad = { readonly Portal: Portal } | { readonly error: RouteModuleLoadError };

let portalLoad: Promise<PortalLoad> | undefined;
let preparedPortal: PortalLoad | undefined;

export function loadGatewayPortal(): Promise<PortalLoad> {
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
    void loadGatewayPortal();
  },
  isLoaded: () => preparedPortal !== undefined && 'Portal' in preparedPortal,
  getModule: () => preparedPortal,
};

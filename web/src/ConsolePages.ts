import { lazyRoute } from './routing/lazyRoute';
import { gatewayPortalModule } from './services/gatewayPortalModule';

export const Operations = lazyRoute(() =>
  import('./operator/Operations').then((module) => ({ default: module.Operations })),
);

export const OperationsRoute = lazyRoute(() =>
  import('./operator/OperationsRoute').then(({ OperationsRoute }) => ({
    default: OperationsRoute,
  })),
);

export const GatewayPortalRoute = lazyRoute(() => {
  gatewayPortalModule.preload();
  return import('./services/GatewayPortalRoute').then(({ GatewayPortalRoute }) => ({
    default: GatewayPortalRoute,
  }));
});

export const ConsoleInventory = lazyRoute(() =>
  import('./ConsoleInventory').then(({ ConsoleInventory }) => ({ default: ConsoleInventory })),
);

export const TriggerPublisherPage = lazyRoute(() =>
  import('./trigger-publisher/TriggerPublisherPage').then((module) => ({
    default: module.TriggerPublisherPage,
  })),
);

export const Documents = lazyRoute(() => import('./documents/Documents'));

export const AgentSurface = lazyRoute(() =>
  import('./agent/AgentRoutes').then((module) => ({ default: module.AgentSurface })),
);
export const SharedAgent = lazyRoute(() =>
  import('./agent/AgentRoutes').then((module) => ({ default: module.SharedAgent })),
);

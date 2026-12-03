import { lazyRoute } from './routing/lazyRoute';

export const ProfileViews = lazyRoute(() =>
  import('./profiles/ProfileViews').then((module) => ({ default: module.ProfileViews })),
);
export const Operations = lazyRoute(() =>
  import('./operator/Operations').then((module) => ({ default: module.Operations })),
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

export const EventGatewayPortal = lazyRoute(() =>
  import('./services/EventGatewayPortal').then((module) => ({
    default: module.EventGatewayPortal,
  })),
);

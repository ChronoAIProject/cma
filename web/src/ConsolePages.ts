import { lazyRoute } from './routing/lazyRoute';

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

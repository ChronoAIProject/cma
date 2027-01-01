import { lazyRoute } from './routing/lazyRoute';

export const Operations = lazyRoute(() =>
  import('./operator/Operations').then((module) => ({ default: module.Operations })),
);

export const TriggerPublisherPage = lazyRoute(() =>
  import('./trigger-publisher/TriggerPublisherPage').then((module) => ({
    default: module.TriggerPublisherPage,
  })),
);

export const Documents = lazyRoute(() => import('./documents/Documents'));

const loadAgentRoutes = () => import('./agent/AgentRoutes');
export const AgentSurface = lazyRoute(() =>
  loadAgentRoutes().then((module) => ({ default: module.AgentSurface })),
);
export const SharedAgent = lazyRoute(() =>
  loadAgentRoutes().then((module) => ({ default: module.SharedAgent })),
);

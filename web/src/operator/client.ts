import type {
  Administration,
  Cma,
  MarketplaceListOptions,
  MarketplaceSummary,
  ProfileKind,
  ResourcePage,
} from '@cma/client';
import { measuredUsageReader } from '../usage/metrics/readMeasuredUsage';
import type { ReadMeasuredUsage } from '../data/usage';
import type { MetricsClient } from '../usage/metrics/model';

export interface OperatorClient {
  readonly readMeasuredUsage: ReadMeasuredUsage;
  readonly adminUsageMetrics: MetricsClient;
  readonly usage: Pick<
    Cma['usage'],
    'summary' | 'sandboxes' | 'sandbox' | 'events' | 'adminSummary' | 'adminSandboxes'
  >;
  readonly admin: Pick<
    Administration,
    | 'listSandboxes'
    | 'sandboxOverview'
    | 'bindingHolds'
    | 'readSandbox'
    | 'sandboxEvents'
    | 'retireSandbox'
    | 'listProfiles'
    | 'retireProfile'
    | 'readSettings'
    | 'readOwnerSandboxQuota'
    | 'changeOwnerSandboxQuota'
    | 'readRuntimeSwitches'
    | 'readEffectiveConfig'
    | 'replaceSettings'
    | 'readSpend'
    | 'recordSpendObservation'
    | 'previewAutoPause'
    | 'pauseIdleNow'
    | 'setSandboxAlwaysOn'
    | 'listActivity'
    | 'listOwnerRequests'
    | 'listActivitySummary'
    | 'searchActivityActors'
    | 'listWarmPools'
    | 'configureWarmPool'
    | 'resizeWarmPool'
    | 'reconcileWarmPool'
  >;
  listPublicProfiles(
    kind: ProfileKind,
    options?: MarketplaceListOptions,
  ): Promise<ResourcePage<MarketplaceSummary>>;
}

export function createOperatorClient(client: Cma): OperatorClient {
  return {
    readMeasuredUsage: measuredUsageReader(client.auth),
    usage: client.usage,
    adminUsageMetrics: client.adminUsageMetrics,
    admin: client.admin,
    listPublicProfiles: (kind, options) => client.marketplace[kind].list(options),
  };
}

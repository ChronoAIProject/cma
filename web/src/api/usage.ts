import type { Agent, AgentListOptions, Cma, OperationOptions } from '@cma/client';
import { agentDisplayTitle } from './agentTitle';
import { measuredUsageReader, type ReadMeasuredUsage } from './measuredUsage';

type LegacyMetricsClient = Pick<
  Cma['usageMetrics'],
  | 'create'
  | 'report'
  | 'sandboxes'
  | 'sandbox'
  | 'series'
  | 'owners'
  | 'options'
  | 'ownerAllocations'
>;
type InitialMetricsClient = Partial<
  Pick<Cma['usageMetrics'], 'createInitial' | 'initialReport' | 'latestInitial' | 'receipt'>
>;
export type MetricsClient = LegacyMetricsClient & InitialMetricsClient;

/** Account usage deliberately exposes only owner-scoped SDK operations. */
export interface UsageClient {
  readonly readMeasuredUsage: ReadMeasuredUsage;
  readonly accountQuotas?: Cma['accountQuotas'];
  readonly sandboxStanding?: Cma['sandboxStanding'];
  readonly usageMetrics: MetricsClient;
  readonly usage: Pick<Cma['usage'], 'events'>;
  readonly agents: {
    list(
      options: AgentListOptions,
    ): Promise<{ readonly items: readonly UsageAgent[]; readonly next?: string | null }>;
    read(id: string, options: OperationOptions): Promise<UsageAgent>;
  };
}

export interface UsageAgent {
  readonly id: string;
  readonly sandboxId: string;
  readonly name: string;
}

function agentName(agent: Pick<Agent, 'id' | 'title' | 'owner_title' | 'runtime_metadata'>) {
  const title = agent.title?.trim();
  const configured =
    agent.owner_title?.trim() ||
    (title !== agent.id && title !== `Agent ${agent.id}` ? title : undefined);
  if (configured) return configured;
  const name = agentDisplayTitle({
    id: agent.id,
    title: agent.title,
    runtimeMetadata: agent.runtime_metadata && {
      workingDirectory: agent.runtime_metadata.working_directory,
      description: agent.runtime_metadata.description,
      descriptionSource: agent.runtime_metadata.description_source,
      descriptionIsSetupPreview: agent.runtime_metadata.description_is_setup_preview,
    },
  });
  return name === 'Untitled task' ? 'Untitled Agent' : name;
}

export function createUsageClient(client: Cma): UsageClient {
  return {
    readMeasuredUsage: measuredUsageReader(client.auth),
    accountQuotas: client.accountQuotas,
    sandboxStanding: client.sandboxStanding,
    usageMetrics: client.usageMetrics,
    usage: client.usage,
    agents: {
      async list(options) {
        const page = await client.agents.list(options);
        return {
          next: page.next,
          items: page.items.map((agent) => ({
            id: agent.id,
            sandboxId: agent.sandbox_id,
            name: agentName(agent),
          })),
        };
      },
      async read(id, options) {
        const agent = await client.agents.read(id, options);
        return { id: agent.id, sandboxId: agent.sandbox.id, name: agentName(agent) };
      },
    },
  };
}

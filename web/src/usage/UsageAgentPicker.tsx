import { AsyncStatus } from '../ui/AsyncStatus';
import { useCallback, useState } from 'react';
import { ProtocolError } from '@cma/client';
import type { UsageClient } from '../api/usage';
import { Button } from '../ui/Button';
import { Picker } from '../ui/Picker';
import { useUsageAgentPage } from '../data/usage/members';
import { resourceScopeId } from '../data/sourceIdentity';
import { useReadVisible as useUsageVisible } from '../data/readScope';
import { MetricsNotice } from './metrics/MetricsNotice';
import { IconChevronDownOutline14 } from '../ui/icons';
import { resourceLabelKey, useSelectedResourceLabel } from './metrics/selectedResourceLabel';
import styles from './metrics/MetricFilters.module.css';

interface AgentPickerProps {
  readonly client: UsageClient;
  readonly sandbox: string;
  readonly value: string;
  readonly active: boolean;
  readonly authorized?: boolean;
  readonly reportScope?: string;
  readonly onChange: (agent: string) => void;
}

export function UsageAgentPicker(props: AgentPickerProps) {
  return props.sandbox ? (
    <AuthorizedAgentChoices
      key={JSON.stringify([props.reportScope, props.sandbox, resourceScopeId(props.client.agents)])}
      {...props}
    />
  ) : (
    <p>Select one of your Sandboxes to optionally choose an Agent.</p>
  );
}

function AuthorizedAgentChoices(props: AgentPickerProps) {
  const authorized = props.authorized !== false;
  const [settled, setSettled] = useState(authorized);
  if (authorized && !settled) setSettled(true);
  // A cached report for a newly entered scope cannot retain a prior disclosure.
  return authorized || settled ? (
    <AgentChoices {...props} />
  ) : (
    <p>Choose a Sandbox to select an Agent.</p>
  );
}

function AgentChoices({
  client,
  sandbox,
  value,
  active,
  authorized = true,
  reportScope,
  onChange,
}: AgentPickerProps) {
  const [open, setOpen] = useState(false);
  const [cursors, setCursors] = useState<readonly (string | undefined)[]>([undefined]);
  const cursor = cursors[cursors.length - 1];
  const visible = useUsageVisible(active && authorized && open);
  const page = useUsageAgentPage(client.agents, sandbox, cursor, visible, reportScope);
  const resolve = useCallback(
    async (signal: AbortSignal) => {
      const agent = await client.agents.read(value, { signal });
      if (agent.id !== value || agent.sandboxId !== sandbox)
        throw new ProtocolError('Agent selection did not match');
      return agent.name.trim() || 'Untitled Agent';
    },
    [client, sandbox, value],
  );
  const selected = useSelectedResourceLabel({
    key: JSON.stringify([
      resourceScopeId(client.agents),
      resourceLabelKey('agent', value, sandbox),
    ]),
    load: resolve,
    active: active && authorized && !!value,
    scope: client.agents,
  });
  const data = authorized || !selected.error ? page.data : undefined;
  const name = !value
    ? 'All Agents in this Sandbox'
    : selected.error
      ? 'Selected Agent unavailable'
      : (selected.name ?? 'Loading Agent…');
  return (
    <div className="usage-metric-selector">
      <div className={styles.header}>
        <span className="usage-filter-label">Agent</span>
        {value && (
          <Button variant="outline" size="sm" onClick={() => onChange('')}>
            Clear Agent
          </Button>
        )}
      </div>
      <Button
        size="md"
        variant="outline"
        placement="usage-discovery-control"
        aria-label={`Agent: ${name}`}
        aria-expanded={open}
        onClick={() => setOpen((previous) => !previous)}
      >
        <span className="usage-discovery-value" title={name}>
          {name}
        </span>
        <IconChevronDownOutline14 />
      </Button>
      <MetricsNotice
        failure={selected.error}
        onRetry={selected.retry}
        retryLabel="Retry Agent name"
      />
      {open && (
        <>
          <p>Shared Sandbox usage. Selecting an Agent reports its Sandbox's shared resources.</p>
          <MetricsNotice failure={page.error} onRetry={page.retry} />
          {!authorized && !data ? (
            <AsyncStatus as="p" live="polite">
              Refreshing usage report…
            </AsyncStatus>
          ) : page.loading ? (
            <AsyncStatus as="p" live="polite">
              Loading owned Sandbox Agents…
            </AsyncStatus>
          ) : null}
          {data && (
            <>
              <Picker
                label="Usage Agent"
                value={value}
                options={[
                  { value: '', label: 'All Agents in this Sandbox' },
                  ...data.items.map((agent) => ({
                    value: agent.id,
                    label: `${agent.name.trim() || 'Untitled Agent'} (${agent.id})`,
                  })),
                  ...(value && !data.items.some((agent) => agent.id === value)
                    ? [{ value, label: name }]
                    : []),
                ]}
                onChange={(agent) => {
                  const choice = data.items.find((item) => item.id === agent);
                  if (choice)
                    selected.remember(
                      JSON.stringify([
                        resourceScopeId(client.agents),
                        resourceLabelKey('agent', agent, sandbox),
                      ]),
                      choice.name.trim() || 'Untitled Agent',
                    );
                  onChange(agent);
                }}
              />
              {data.items.length === 0 && <p>No Agents in this Sandbox.</p>}
              <div className="usage-metric-actions">
                <Button
                  variant="outline"
                  size="sm"
                  disabled={!authorized || cursors.length === 1}
                  onClick={() => setCursors((previous) => previous.slice(0, -1))}
                >
                  Previous Agents
                </Button>
                <Button
                  variant="outline"
                  size="sm"
                  disabled={!authorized || !data.next}
                  onClick={() => {
                    const next = data.next;
                    if (next && !cursors.includes(next))
                      setCursors((previous) => [...previous, next]);
                  }}
                >
                  Next Agents
                </Button>
              </div>
            </>
          )}
        </>
      )}
    </div>
  );
}

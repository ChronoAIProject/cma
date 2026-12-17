import { useState } from 'react';
import { Button } from '../../ui/Button';
import actions from '../ServiceActions.module.css';
import { readStudioAgents } from '../../data/services/channels/studio';
import { StudioOptions } from './StudioOptions';
import { DiscoveryStatus, useStudioRead } from './StudioDiscovery';
import { Choice, Section, TextField } from './FieldControls';
import { optional, object, records, text } from '../channelForm/model';
import { useRelayCapabilities } from '../RelayCapabilities';
import { agentIdError, providerSlugMessage } from './contracts/fields';
import {
  customGroupingApplies,
  fitPartition,
  partitionIssue,
  partitionKeys,
  partitionKeyUnavailable,
} from './contracts/grouping';
import { CredentialsFields } from './CredentialFields';
import { ProfileFields } from './ProfileFields';
import { AdvancedFields, bind, type EditorFields } from './StudioFields';
import { ReplyFields } from './ReplyFields';

function ProviderFields({
  value,
  onChange,
  agents,
}: EditorFields & { agents?: ReturnType<typeof useStudioAgents> }) {
  const field = bind({ value, onChange }, '/provider');
  const target = object(value.target);
  return (
    <Section title="Agent target">
      {!agents ? (
        <>
          <p>Provider: {String(value.slug ?? 'Unavailable')}</p>
          <p>
            {target.type === 'existing_agent'
              ? `Existing agent: ${String(target.agent_id)}`
              : 'Agent created from this channel’s settings'}
          </p>
        </>
      ) : (
        <>
          <StudioOptions
            className="studio-agent-rows"
            {...field('/target/type', 'Choose an agent target', 'profile')}
            options={[
              {
                value: 'existing_agent',
                label: 'Use an existing agent',
                description: 'Send events to an Agent you already use.',
              },
              {
                value: 'profile',
                label: 'Create an agent from these settings',
                description: 'Use a dedicated Agent for this channel.',
              },
            ]}
            onChange={(type) =>
              field('/target', '').onChange(
                type === 'existing_agent' ? { type, agent_id: '' } : { type },
              )
            }
          />
          {target.type === 'existing_agent' && (
            <ExistingAgent
              id={text(target.agent_id)}
              onChange={field('/target/agent_id', '').onChange}
              agents={agents}
            />
          )}
        </>
      )}
    </Section>
  );
}

export function useStudioAgents(active: boolean) {
  // The CMA inventory read has its own authority. A refusal leaves manual entry available.
  return useStudioRead(active, readStudioAgents, () => {}, true);
}

function ExistingAgent({
  id,
  onChange,
  agents,
}: {
  id: string;
  onChange: (id: string) => void;
  agents: ReturnType<typeof useStudioAgents>;
}) {
  const [manual, setManual] = useState(false);
  const rows = agents.read.status === 'ready' ? agents.read.value.items : [];
  const available = rows.some((agent) => agent.id === id);
  return (
    <>
      <DiscoveryStatus status={agents.read.status} resource="Agents" retry={agents.retry} />
      {agents.read.status === 'ready' && rows.length === 0 && <p>No eligible Agents found.</p>}
      {rows.length > 0 && (
        <StudioOptions
          className="studio-agent-rows"
          label="Eligible Agents"
          value={id}
          options={rows.map((agent) => ({ value: agent.id, label: agent.title || agent.id }))}
          onChange={onChange}
        />
      )}
      {id && !available && agents.read.status === 'ready' && (
        <p>Agent ID is outside the listed Agents. Check that you can use this Agent.</p>
      )}
      {!manual && rows.length > 0 && (!id || available) ? (
        <Button variant="outline" size="sm" onClick={() => setManual(true)}>
          Enter Agent ID
        </Button>
      ) : (
        <TextField
          label="Agent ID"
          path="/provider/target/agent_id"
          value={id}
          validationMessage={agentIdError(id)}
          onChange={onChange}
          required
        />
      )}
    </>
  );
}

export function GroupingFields({ value, onChange }: EditorFields) {
  const discovery = useRelayCapabilities();
  const field = bind({ value, onChange });
  const partition = object(value.partition);
  const options = partitionKeys.map((option) => ({
    ...option,
    unavailable: partitionKeyUnavailable(discovery, option.value, value.sources),
  }));
  const customOptions = [
    { value: '', label: 'Use the same grouping' },
    ...partitionKeys.filter(({ value }) => ['fixed', 'event_subject', 'per_event'].includes(value)),
  ];
  return (
    <Section title="Grouping">
      <Choice
        {...field('/partition/key', 'Group incoming messages by')}
        options={options}
        includeValueInName
        onChange={(key) =>
          onChange(
            fitPartition(discovery, {
              ...value,
              partition: { ...partition, version: partition.version ?? 1, key },
            }),
          )
        }
      />
      {(customGroupingApplies(discovery, value.sources) || partition.custom_key != null) && (
        <Choice
          {...field('/partition/custom_key', 'Group custom events by', '')}
          includeValueInName
          options={customOptions.map((option) => ({
            ...option,
            unavailable: partitionIssue(
              discovery,
              optional(partition, 'custom_key', option.value || undefined),
              value.sources,
            )?.message,
          }))}
          onChange={(key) => field('/partition/custom_key', '').onChange(key || undefined)}
        />
      )}
    </Section>
  );
}

export function AgentPanel({
  value,
  onChange,
  credentials,
  create,
  agents,
  onEditAccess,
}: EditorFields & {
  credentials: EditorFields;
  create: boolean;
  agents?: ReturnType<typeof useStudioAgents>;
  onEditAccess?: () => void;
}) {
  const field = bind({ value, onChange });
  const provider = object(value.provider);
  const existing = object(provider.target).type === 'existing_agent';
  const grouping = partitionKeys.find(({ value: key }) => key === object(value.partition).key);
  const profile = (
    <ProfileFields
      value={object(value.profile)}
      onChange={field('/profile', '').onChange}
      guided={create}
      immutableIdentity={!create}
    />
  );
  return (
    <>
      <ProviderFields value={provider} onChange={field('/provider', '').onChange} agents={agents} />
      {(!create || !existing) && profile}
      {create && (
        <>
          <section
            className={`studio-connection ${actions.actionGrid}`}
            aria-label="Grouping and replies"
          >
            <p>
              {grouping?.label} ·{' '}
              {object(value.reply).auto_final ? 'Automatic final replies' : 'No automatic reply'}
            </p>
            <AdvancedFields title="Customize grouping & access">
              <GroupingFields value={value} onChange={onChange} />
              {onEditAccess && (
                <Button variant="outline" size="sm" onClick={onEditAccess}>
                  Edit sender access
                </Button>
              )}
              <ReplyFields value={value} onChange={onChange} />
              {records(object(value.reply).sinks).some(({ type }) => type === 'result_webhook') && (
                <CredentialsFields
                  {...credentials}
                  title="Channel HMAC credentials"
                  keys={[]}
                  hmac
                  create
                />
              )}
            </AdvancedFields>
          </section>
          {existing && (
            <details className="channel-advanced">
              <summary>Agent configuration</summary>
              {profile}
            </details>
          )}
          <AdvancedFields title="Advanced provider settings">
            <TextField
              {...field('/provider/slug', 'Provider')}
              validationMessage={providerSlugMessage(provider.slug)}
              required
            />
          </AdvancedFields>
        </>
      )}
      <CredentialsFields
        {...credentials}
        title="Agent provider credentials"
        keys={['agent_key']}
        create={create}
      />
    </>
  );
}

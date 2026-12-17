import { useRef, type RefObject } from 'react';
import { Button } from '../../ui/Button';
import actions from '../ServiceActions.module.css';
import { recoverFocus } from '../../ui/plate';
import { ChannelNodeIcon } from '../ChannelNodeIcon';
import { Choice, Section } from './FieldControls';
import { useServerFieldError } from './FieldIssues';
import { object, records, text, without, type Fields } from '../channelForm/model';
import { AdmissionFields } from './AdmissionFields';
import { ChannelIdentity, SourceRow, type Facts } from './ConnectionPanel';
import { choicePlatform, sourceLabel } from './ReviewPanel';
import { DiscoveryStatus } from './StudioDiscovery';
import { bind, type EditorFields } from './StudioFields';
import { StudioOptions } from './StudioOptions';
import { fitPartition } from './contracts/grouping';
import { nextSource } from './contracts/sources';
import { createSourceDraft, sourceCatalogue, type ConnectionChoice } from './contracts/catalogue';
import type { EntityKey, SourceDraft } from './types';

const studioPlatforms = [
  { key: 'discord', label: 'Discord', description: 'Server and direct messages' },
  { key: 'telegram', label: 'Telegram', description: 'Bot messages and groups' },
  { key: 'lark', label: 'Lark / Feishu', description: 'Team chats and events' },
  { key: 'whatsapp', label: 'WhatsApp', description: 'Business messages' },
  { key: 'custom', label: 'Custom webhook', description: 'Events from your services' },
  { key: 'github', label: 'GitHub App', description: 'Repository and installation events' },
] as const;

export function ConnectFields({
  value,
  onChange,
  credentials,
  facts,
  sources,
  entity,
  index,
  select,
  remembered,
}: EditorFields & {
  credentials: EditorFields;
  facts: Facts;
  sources: readonly SourceDraft[];
  entity: EntityKey;
  index: number;
  select: (index: number) => void;
  remembered: RefObject<Map<number, Map<string, Fields>>>;
}) {
  const error = useServerFieldError('/sources');
  const gateway = facts.capabilities.gateway;
  const rows = records(value.sources);
  const addSource = useRef<HTMLButtonElement>(null);
  const managed = value.connection_ref != null;
  const current: Fields | undefined = managed ? { type: 'managed_telegram' } : rows[index];
  const currentPlatform = managed
    ? 'telegram'
    : current?.type === 'nyxid_relay'
      ? current.platform === 'feishu'
        ? 'lark'
        : current.platform
      : current?.type === 'native_lark'
        ? 'lark'
        : current?.type;
  const selected = text(currentPlatform);
  const provider = text(object(value.provider).slug);
  const catalog = sourceCatalogue(facts.capabilities, sources, provider, sources[index]?.entity);
  const field = bind({ value, onChange });
  const choicesFor = (platform: unknown) =>
    catalog.choices.filter(
      ({ choice }) =>
        choicePlatform(choice) === platform ||
        (platform === 'lark' && choicePlatform(choice) === 'feishu'),
    );
  const choices = choicesFor(selected);
  const key = (type: unknown, platform?: unknown) =>
    type === 'nyxid_relay' ? String(platform) + '-relay' : String(type);
  function choose(choice: ConnectionChoice) {
    const variants = remembered.current.get(index) ?? new Map<string, Fields>();
    if (current)
      variants.set(
        key(current.type, current.platform),
        managed
          ? {
              connection_ref: value.connection_ref,
              connection_admission: value.connection_admission,
            }
          : current,
      );
    remembered.current.set(index, variants);
    const source = createSourceDraft(choice, entity);
    const cached = variants.get(
      key(choice.type, choice.type === 'nyxid_relay' ? choice.platform : undefined),
    );
    const next = without(value, ['connection_ref', 'connection_admission']);
    if (source.kind === 'managed_telegram') {
      onChange(
        fitPartition(gateway, {
          ...next,
          sources: [],
          connection_ref: '',
          connection_admission: { type: 'allowlist', sender_ids: [] },
          ...cached,
        }),
      );
    } else if (source.kind === 'manual') {
      onChange(
        fitPartition(gateway, {
          ...next,
          sources: [...rows.slice(0, index), cached ?? source.source, ...rows.slice(index + 1)],
        }),
      );
    }
  }
  const canChoose = (item: (typeof choices)[number]) =>
    item.state === 'supported' ||
    (item.choice.type === 'github' && gateway.authoring?.dynamic_sources_writes_enabled === true);
  return (
    <>
      <ChannelIdentity value={value} onChange={onChange} />
      {(rows.length > 1 || (rows.length > 0 && !current)) && (
        <Choice
          label="Editing source"
          value={String(index)}
          options={[
            ...rows.map((row, i) => ({
              value: String(i),
              label: sourceLabel({
                type: text(row.type),
                platform: text(row.platform),
              }),
            })),
            ...(!current ? [{ value: String(index), label: 'New source' }] : []),
          ]}
          onChange={(choice) => select(Number(choice))}
        />
      )}
      <StudioOptions
        className="studio-platforms"
        label="Source platform"
        path="/sources"
        value={selected}
        options={studioPlatforms.map(({ key, label, description }) => ({
          value: key,
          label,
          description,
          icon: (
            <ChannelNodeIcon node={{ identity: key, selection: { kind: 'producer', index } }} />
          ),
          unavailable:
            selected === key || choicesFor(key).some(canChoose)
              ? undefined
              : (choicesFor(key)[0]?.reason ?? 'Unavailable for this channel.'),
        }))}
        onChange={(platform) => {
          const option = choicesFor(platform).find(canChoose);
          if (option) choose(option.choice);
        }}
      />
      {error && <p className="channel-field-error">{error}</p>}
      {!selected && <p>Choose a source to see its connection settings.</p>}
      <DiscoveryStatus
        status={gateway.status}
        resource="sources"
        loadingResource="available sources"
        retry={gateway.retry}
      />
      {catalog.max !== undefined && rows.length > 1 && (
        <p>
          {catalog.used} of {catalog.max} sources
        </p>
      )}
      {selected && (
        <section
          className={`studio-connection ${actions.actionGrid}`}
          aria-label="Connection settings"
        >
          <h3>
            {studioPlatforms.find(({ key }) => key === selected)?.label ?? selected} connection
          </h3>
          {choices.length > 1 && (
            <StudioOptions
              label="Connection method"
              value={key(current?.type, current?.platform)}
              options={choices.map((item) => {
                const choice = item.choice;
                const relay = choice.type === 'nyxid_relay';
                return {
                  value: key(choice.type, relay ? choice.platform : undefined),
                  label: relay
                    ? choice.platform === 'feishu'
                      ? 'Feishu Relay'
                      : 'Relay'
                    : choice.type === 'managed_telegram'
                      ? 'Managed'
                      : 'Direct',
                  description: relay
                    ? 'Use an existing NyxID connection.'
                    : choice.type === 'managed_telegram'
                      ? 'Use a saved Telegram bot.'
                      : selected === 'telegram'
                        ? 'Bring your own bot token.'
                        : undefined,
                  unavailable: canChoose(item) ? undefined : item.reason,
                };
              })}
              onChange={(type) => {
                const option = choices.find(
                  ({ choice }) =>
                    key(
                      choice.type,
                      choice.type === 'nyxid_relay' ? choice.platform : undefined,
                    ) === type,
                );
                if (option) choose(option.choice);
              }}
            />
          )}
          {managed ? (
            <Section title="Managed Telegram connection">
              <Choice
                {...field('/connection_ref', 'Saved Telegram connection')}
                options={[
                  {
                    value: '',
                    label: 'Choose a connection',
                    unavailable: 'Select a ready connection.',
                  },
                  ...facts.entries.map((item) => ({
                    value: item.connection_ref,
                    label: item.label || item.connection_ref,
                    unavailable: item.status === 'ready' ? undefined : item.status,
                  })),
                ]}
              />
              <DiscoveryStatus
                status={facts.connections.read.status}
                resource="connections"
                retry={facts.connections.retry}
              />
              {facts.connections.read.status === 'ready' &&
                !facts.more &&
                facts.capabilities.managedConnections?.length === 0 && (
                  <p>No eligible managed connections.</p>
                )}
              {facts.more && (
                <Button variant="outline" size="sm" onClick={facts.more}>
                  Load more connections
                </Button>
              )}
              <AdmissionFields
                {...field('/connection_admission', 'Connection admission')}
                restrictNewScope={false}
              />
            </Section>
          ) : (
            current && (
              <SourceRow
                value={value}
                onChange={onChange}
                credentials={credentials}
                index={index}
                create
                facts={facts}
              />
            )
          )}
        </section>
      )}
      {!managed && current && (
        <div className="service-actions">
          <Button
            variant="outline"
            size="sm"
            ref={addSource}
            disabled={!nextSource(gateway, rows, provider)}
            onClick={() => select(rows.length)}
          >
            Add source
          </Button>
          {rows.length > 1 && (
            <Button
              variant="danger"
              size="sm"
              onClick={() => {
                select(Math.max(0, index - 1));
                const variants = remembered.current;
                variants.delete(index);
                for (let at = index + 1; at < rows.length; at++) {
                  const preceding = variants.get(at);
                  variants.delete(at);
                  if (preceding) variants.set(at - 1, preceding);
                }
                onChange(
                  fitPartition(gateway, { ...value, sources: rows.filter((_, i) => i !== index) }),
                );
                recoverFocus(addSource.current);
              }}
            >
              Remove source
            </Button>
          )}
        </div>
      )}
    </>
  );
}

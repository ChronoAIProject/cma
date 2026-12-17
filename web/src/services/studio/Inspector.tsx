import { useLayoutEffect, useId, useRef, useState, type ReactNode } from 'react';
import { Button } from '../../ui/Button';
import { recoverFocus } from '../../ui/plate';
import { Tabs, Tab, TabList, TabPanel } from '../../ui/Tabs';
import './Inspector.css';
import { SavedJson } from './SavedJson';
import type { DraftPreview } from './configurationPreview';
import { ChannelToolsets } from '../ChannelToolsets';
import type { Channel } from '../channelTypes';
import { ChannelEndpoints } from '../ChannelEndpoints';
import { AdmissionSummary, isMessageSource } from './AdmissionFields';
import {
  channelNodes,
  consumerConfig,
  list,
  object,
  platformName,
  producerScope,
  routing,
  selectionKey,
  text,
  words,
  type ChannelSelection,
} from '../channelTopology';

type Fact = readonly [string, ReactNode];
function Facts({ facts }: { readonly facts: readonly Fact[] }) {
  return (
    <dl className="channel-inspector__facts">
      {facts.map(([label, value]) => (
        <div key={label}>
          <dt>{label}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}
function readableList(value: unknown, fallback = 'None'): string {
  const values = list(value).filter((entry): entry is string => typeof entry === 'string');
  return values.length > 0 ? values.join(', ') : fallback;
}
function ProducerFacts({ channel, index }: { readonly channel: Channel; readonly index: number }) {
  const source = object(channel.definition.sources[index]);
  const endpoints: Partial<Channel['endpoints']> =
    source.type === 'custom'
      ? { custom_event_url: channel.endpoints.custom_event_url }
      : source.type === 'telegram'
        ? { telegram_webhook_url: channel.endpoints.telegram_webhook_url }
        : source.type === 'native_lark'
          ? { native_lark_webhook_url: channel.endpoints.native_lark_webhook_url }
          : source.type === 'whatsapp'
            ? { whatsapp_webhook_url: channel.endpoints.whatsapp_webhook_url }
            : { nyxid_callback_url: channel.endpoints.nyxid_callback_url };
  const facts: Fact[] = [];
  if (source.type === 'custom') facts.push(['Access policy', words(object(source.auth).type)]);
  if (source.type === 'discord') {
    facts.push(['Connection', 'Direct Discord bot']);
    if (channel.native_discord_activation)
      facts.push(['Activation', channel.native_discord_activation.detail]);
  }
  if (source.type === 'native_lark') {
    const identity = object(source.identity);
    facts.push(
      ['Connection', `Direct ${platformName(identity.region)} app`],
      ['Region', platformName(identity.region)],
      ['App ID', text(identity.app_id)],
      ['Tenant key', text(identity.tenant_key)],
      ['Bot open ID', text(identity.bot_open_id)],
      ['Setup', 'Separate app and webhook; keep existing NyxID app webhooks unchanged.'],
      ['Replies', 'Text replies to admitted conversations'],
    );
  }
  if (source.type === 'whatsapp')
    facts.push(
      ['Connection', 'Direct WhatsApp Business'],
      ['Meta app ID', text(source.app_id)],
      ['Business account ID', text(source.waba_id)],
      ['Phone number ID', text(source.phone_number_id)],
    );
  if (source.type === 'nyxid_relay')
    facts.push(
      ['Routes', readableList(source.route_ids, 'No routes attached')],
      [
        'Verification',
        source.trust_normalized === true
          ? 'NyxID normalized events'
          : 'Signed relay; platform policy applies',
      ],
    );
  if (source.bot_username) facts.push(['Bot username', text(source.bot_username)]);
  if (source.bot_id) facts.push(['Bot identity', text(source.bot_id)]);
  return (
    <>
      {isMessageSource(source.type) ? (
        <AdmissionSummary
          key={producerScope(channel, index)}
          admission={source.admission}
          version={channel.version}
          connected={source.type === 'telegram' && Boolean(channel.definition.connection_ref)}
        />
      ) : null}
      {facts.length ? <Facts facts={facts} /> : null}
      {source.type !== 'discord' ? <ChannelEndpoints endpoints={endpoints} /> : null}
    </>
  );
}
function ConsumerFacts({ channel, id }: { readonly channel: Channel; readonly id: string }) {
  const consumer = consumerConfig(channel, id);
  const provider = object(consumer.provider);
  const target = object(provider.target);
  const reply = object(consumer.reply);
  const autoFinal =
    typeof reply.auto_final === 'boolean'
      ? reply.auto_final
      : object(channel.definition.reply).auto_final;
  return (
    <Facts
      facts={[
        ['Consumer ID', id],
        [
          'Provider',
          text(provider.slug, id === 'default' ? channel.provider.slug : 'Not recorded'),
        ],
        ['Binding', text(provider.binding_id, 'Not recorded')],
        ['Target', target.type === 'existing_agent' ? text(target.agent_id) : 'Agent from profile'],
        ['Setup', consumer.pending === true ? 'Binding pending' : 'Recorded binding'],
        [
          'Automatic reply',
          typeof autoFinal === 'boolean' ? (autoFinal ? 'Enabled' : 'Disabled') : 'Not recorded',
        ],
        ['Reply destination', reply.destination === 'default' ? 'Channel default' : 'Event origin'],
      ]}
    />
  );
}
export function Inspector({
  channel,
  selection,
  id,
  children,
  open = true,
  onClose = () => {},
  onSelect,
  initialSection = 'overview',
  sendAvailable = true,
  testsAvailable = true,
  renderSend,
  tests,
  activity,
  danger,
  previewDraft,
}: {
  readonly channel: Channel;
  readonly selection: ChannelSelection;
  readonly id: string;
  readonly children: ReactNode;
  readonly open?: boolean;
  readonly onClose?: () => void;
  readonly onSelect?: (selection: ChannelSelection, section?: 'overview' | 'send') => void;
  readonly initialSection?: 'overview' | 'activity' | 'send';
  readonly sendAvailable?: boolean;
  readonly testsAvailable?: boolean;
  readonly renderSend?: (configureRoutes: () => void) => ReactNode;
  readonly tests?: ReactNode;
  readonly activity?: ReactNode;
  readonly danger?: ReactNode;
  readonly previewDraft?: () => DraftPreview;
}) {
  const heading = useId();
  const drawerRef = useRef<HTMLElement>(null);
  const [routeFocus, requestRouteFocus] = useState(0);
  const handledRouteFocus = useRef(0);
  const titleRef = useRef<HTMLHeadingElement>(null);
  const opener = useRef<HTMLElement>(undefined);
  const { producers, consumers, toolsets } = channelNodes(channel);
  const selected = [...producers, ...consumers, toolsets].find(
    (node) => node.key === selectionKey(selection),
  );
  const selectedProducer =
    selection.kind === 'producer' ? object(channel.definition.sources[selection.index]) : undefined;
  const defaultTargets = list(routing(channel).default_targets);
  const recipients = defaultTargets.length
    ? consumers.filter(
        (node) => node.selection.kind === 'consumer' && defaultTargets.includes(node.selection.id),
      )
    : consumers.filter(
        (node) => node.selection.kind === 'consumer' && node.selection.id === 'default',
      );
  const outboundSources = producers.filter((node) => {
    if (node.selection.kind !== 'producer') return false;
    const source = object(channel.definition.sources[node.selection.index]);
    return (
      source.type === 'nyxid_relay' &&
      list(source.route_ids).some((id) => typeof id === 'string' && id.trim())
    );
  });
  const newProducer = selection.kind === 'producer' && selection.index === producers.length;
  const title =
    selection.kind === 'channel'
      ? 'Channel settings'
      : selection.kind === 'toolsets'
        ? 'Event tools'
        : newProducer
          ? 'New producer'
          : (selected?.title ?? 'Node unavailable');
  const defaultTab =
    initialSection === 'send' ? 'send' : selection.kind === 'consumer' ? 'agent' : 'connection';
  const selectionId = `${selectionKey(selection)}/${initialSection}`;
  const [tab, setTab] = useState(defaultTab);
  const [currentId, setCurrentId] = useState(selectionId);
  if (selectionId !== currentId) {
    setCurrentId(selectionId);
    setTab(defaultTab);
  }
  useLayoutEffect(() => {
    if (!open) return;
    const previous = document.activeElement;
    if (previous instanceof HTMLElement && !previous.closest('.studio-drawer'))
      opener.current = previous;
    recoverFocus(titleRef.current);
  }, [open, selectionId]);

  useLayoutEffect(() => {
    if (tab !== 'connection' || handledRouteFocus.current === routeFocus) return;
    handledRouteFocus.current = routeFocus;
    const selector = '[data-studio-editor] [data-studio-focus="relay-routes"]';
    recoverFocus(drawerRef.current?.querySelector<HTMLElement>(selector));
  }, [tab, routeFocus]);

  function close() {
    onClose();
    recoverFocus(opener.current);
  }

  const details =
    selection.kind === 'producer' && !newProducer ? (
      <ProducerFacts channel={channel} index={selection.index} />
    ) : selection.kind === 'consumer' ? (
      <ConsumerFacts channel={channel} id={selection.id} />
    ) : (
      selection.kind === 'channel' && (
        <>
          <Facts
            facts={[
              ['Conversation grouping', words(object(channel.definition.partition).key)],
              [
                'Default recipients',
                readableList(routing(channel).default_targets, 'Default consumer'),
              ],
              ['Routing rules', list(routing(channel).rules).length],
              ['Configuration version', channel.version],
            ]}
          />
          <ChannelEndpoints endpoints={channel.endpoints} />
        </>
      )
    );
  return (
    <aside
      className="studio-drawer"
      ref={drawerRef}
      id={id}
      hidden={!open}
      aria-labelledby={heading}
      onKeyDown={(event) => {
        if (event.key === 'Escape' && !event.defaultPrevented) {
          event.stopPropagation();
          close();
        }
      }}
    >
      <header className="studio-drawer__heading">
        <div>
          <h2 id={heading} ref={titleRef} tabIndex={-1}>
            {title}
          </h2>
          <p>Saved version {channel.version}</p>
        </div>
        <Button variant="outline" size="sm" onClick={close}>
          Close
        </Button>
      </header>
      {selection.kind === 'toolsets' && <ChannelToolsets channel={channel} />}
      {initialSection === 'activity' && (
        <section aria-label="Activity">
          <h3>Activity</h3>
          {activity}
        </section>
      )}
      <div hidden={selection.kind === 'toolsets' || initialSection === 'activity'}>
        <Tabs selected={tab} onSelect={setTab}>
          <TabList label="Channel inspector" className="studio-drawer__tabs">
            <Tab id="connection">Connection</Tab>
            <Tab id="agent">Agent &amp; Replies</Tab>
            <Tab id="send">Send Message</Tab>
            <Tab id="advanced">
              <span className="studio-drawer__full-label" aria-hidden="true">
                Advanced / JSON
              </span>
              <span className="studio-drawer__short-label" aria-hidden="true">
                JSON
              </span>
              <span className="sr-only">Advanced / JSON</span>
            </Tab>
          </TabList>
          <TabPanel id="connection" className="studio-drawer__body" keepMounted>
            {selection.kind !== 'consumer' ? (
              details
            ) : (
              <p>Select a source on the canvas to review its connection.</p>
            )}
          </TabPanel>
          <TabPanel id="agent" className="studio-drawer__body" keepMounted>
            {selection.kind === 'consumer' && details}
            {selection.kind === 'producer' && (
              <>
                <Facts
                  facts={[
                    ['Grouping', words(object(channel.definition.partition).key)],
                    [
                      'Automatic reply',
                      object(channel.definition.reply).auto_final ? 'Enabled' : 'Disabled',
                    ],
                    [
                      'Default routing',
                      recipients.length
                        ? recipients.map((node) => node.title).join(', ')
                        : 'No Agent configured',
                    ],
                  ]}
                />
                {onSelect && (
                  <div className="studio-map-stack__actions">
                    <Button
                      variant="outline"
                      size="sm"
                      onClick={() => onSelect({ kind: 'channel' })}
                    >
                      Open channel grouping and replies
                    </Button>
                    {recipients.map((node) => (
                      <Button
                        key={node.key}
                        variant="outline"
                        size="sm"
                        onClick={() => onSelect(node.selection)}
                      >
                        Open {node.title}
                      </Button>
                    ))}
                  </div>
                )}
              </>
            )}
          </TabPanel>
          <TabPanel id="send" className="studio-drawer__body" keepMounted>
            {renderSend?.(() => {
              requestRouteFocus((request) => request + 1);
              setTab('connection');
            })}
            {!sendAvailable &&
              (selectedProducer ? (
                <p>
                  {newProducer
                    ? 'Save this source before sending a message.'
                    : selectedProducer.type === 'nyxid_relay'
                      ? 'Send is unavailable for this relay. Check the gateway’s outbound capability and your access.'
                      : 'Send is unavailable for this source. Manual messages can be sent through eligible relay sources.'}
                </p>
              ) : (
                <>
                  <p>Choose a saved relay source to send a message.</p>
                  {renderSend && onSelect && outboundSources.length > 0 && (
                    <div className="studio-map-stack__actions">
                      {outboundSources.map((node) => (
                        <Button
                          key={node.key}
                          variant="outline"
                          size="sm"
                          onClick={() => onSelect(node.selection, 'send')}
                        >
                          Send through {node.title}
                        </Button>
                      ))}
                    </div>
                  )}
                </>
              ))}
          </TabPanel>
          <TabPanel id="advanced" className="studio-drawer__body" keepMounted>
            <SavedJson
              key={selectionId}
              channel={channel}
              selection={selection}
              draft={open && tab === 'advanced' ? previewDraft?.() : undefined}
            />
            {danger && (
              <section aria-label="Danger zone">
                <h3>Danger zone</h3>
                {danger}
              </section>
            )}
          </TabPanel>
          <div
            data-studio-editor={tab}
            data-studio-selection={selection.kind}
            hidden={!['connection', 'agent'].includes(tab)}
          >
            {children}
          </div>
          <div
            hidden={
              !testsAvailable || tab !== (selection.kind === 'consumer' ? 'agent' : 'connection')
            }
          >
            {tests}
          </div>
        </Tabs>
      </div>
    </aside>
  );
}

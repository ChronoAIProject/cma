import { Button } from '../ui/Button';
import { useId, type Ref } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { PageHeader } from '../ui/PageHeader';
import { DeliveryFlow } from './DeliveryFlow';
import type { ChannelNode } from './channelTopology';
import './ChannelMap.css';

const illustration: readonly (readonly ChannelNode[])[] = [
  [
    {
      key: 'app',
      selection: { kind: 'producer', index: 0 },
      title: 'Your application',
      subtitle: 'Custom events',
      detail: 'Bring your own event source',
      identity: 'custom',
    },
    {
      key: 'chat',
      selection: { kind: 'producer', index: 1 },
      title: 'Your conversations',
      subtitle: 'Messaging platforms',
      detail: 'Connect the places you work',
      identity: 'telegram',
    },
  ],
  [
    {
      key: 'channel',
      selection: { kind: 'channel' },
      title: 'Event channel',
      subtitle: 'One connected journey',
      detail: 'Route each event to its agent',
    },
  ],
  [
    {
      key: 'agent',
      selection: { kind: 'consumer', id: 'illustration' },
      title: 'Chrono Agent',
      subtitle: 'Your managed agent',
      detail: 'Put your agents to work',
      identity: 'cma',
    },
  ],
];
export function GatewayWelcome({
  kind,
  onCreate,
  loading,
  headingRef,
}: {
  readonly kind: 'channel' | 'consumer';
  readonly onCreate?: () => void;
  readonly loading?: boolean;
  readonly headingRef?: Ref<HTMLHeadingElement>;
}) {
  const descriptionId = useId();
  return (
    <section
      className="gateway-welcome"
      aria-label={`${kind === 'channel' ? 'Channel' : 'Consumer'} workspace`}
    >
      <PageHeader
        wrapIdentity
        placement="gateway-welcome__copy"
        headingRef={headingRef}
        breadcrumb={[{ label: 'Event Gateway' }]}
        title={kind === 'channel' ? 'Connect events to action' : 'An agent for every event'}
        description={
          kind === 'channel'
            ? 'Bring your sources and agents together. Choose a channel in the sidebar to explore its delivery map.'
            : 'Choose a consumer in the sidebar, or connect a new agent to the conversations that matter.'
        }
        actions={
          onCreate && (
            <Button variant="primary" onClick={onCreate}>
              New {kind}
            </Button>
          )
        }
      >
        {/* Keep the welcome header steady when the initial read settles. */}
        {loading === undefined ? null : (
          <p>
            {loading ? (
              <AsyncStatus as="span" kind="loading" message={`Loading ${kind}s…`} />
            ) : (
              <br aria-hidden="true" />
            )}
          </p>
        )}
      </PageHeader>
      <figure
        className="gateway-welcome__diagram"
        aria-label="Illustrative event journey"
        aria-describedby={descriptionId}
      >
        <DeliveryFlow groups={illustration} illustrative />
        <figcaption>
          From your sources to your agents · An example of what you can connect
          <span id={descriptionId} hidden>
            An event channel routes events from applications and messaging platforms to a Chrono
            Agent.
          </span>
        </figcaption>
      </figure>
    </section>
  );
}

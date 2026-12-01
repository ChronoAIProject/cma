import { useId } from 'react';
import { Button } from '../ui/Button';
import { ChannelNodeContent } from './ChannelNodeContent';
import type { ChannelNode } from './channelTopology';
import './ChannelMap.css';

const illustration: readonly (readonly [ChannelNode, ...ChannelNode[]])[] = [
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
  loading = false,
}: {
  readonly kind: 'channel' | 'consumer';
  readonly onCreate?: () => void;
  readonly loading?: boolean;
}) {
  const titleId = useId();
  const descriptionId = useId();
  return (
    <section
      className="gateway-welcome"
      aria-label={`${kind === 'channel' ? 'Channel' : 'Consumer'} workspace`}
    >
      <div className="gateway-welcome__copy">
        <p className="gateway-welcome__eyebrow">Event Gateway</p>
        <h1>{kind === 'channel' ? 'Connect events to action' : 'An agent for every event'}</h1>
        <p>
          {kind === 'channel'
            ? 'Bring your sources and agents together. Choose a channel in the sidebar to explore its delivery map.'
            : 'Choose a consumer in the sidebar, or connect a new agent to the conversations that matter.'}
        </p>
        {onCreate ? (
          <Button variant="primary" onClick={onCreate}>
            New {kind}
          </Button>
        ) : null}
        {loading ? <p role="status">Loading {kind}s…</p> : null}
      </div>
      <figure
        className="gateway-welcome__diagram"
        aria-labelledby={titleId}
        aria-describedby={descriptionId}
      >
        <div className="gateway-welcome__flow">
          {illustration.map((group) => (
            <div className="gateway-welcome__stage" key={group[0].key}>
              {group.map((node) => (
                <div
                  className="channel-map__node channel-map__node--illustration"
                  key={node.key}
                  data-kind={node.selection.kind}
                >
                  <ChannelNodeContent node={node} />
                </div>
              ))}
            </div>
          ))}
        </div>
        <figcaption>
          <span className="sr-only" id={titleId}>
            Illustrative event journey
          </span>
          <span id={descriptionId}>
            Custom events and conversations flow through an event channel to a Chrono Agent.
          </span>
        </figcaption>
      </figure>
    </section>
  );
}

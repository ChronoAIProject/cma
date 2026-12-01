import { ChannelNodeIcon } from './ChannelNodeIcon';
import type { ChannelNode } from './channelTopology';

export function ChannelNodeContent({ node: value }: { readonly node: ChannelNode }) {
  return (
    <>
      <span className="channel-map__icon" aria-hidden="true" data-identity={value.identity}>
        <ChannelNodeIcon node={value} />
      </span>
      <span className="channel-map__text">
        <strong title={value.title}>{value.title}</strong>{' '}
        <span title={value.subtitle}>{value.subtitle}</span>{' '}
        <small title={value.detail} data-pending={value.pending || undefined}>
          {value.detail}
        </small>
      </span>
    </>
  );
}

import { useGatewayConsumers } from '../data/services/topology';
import type { BotClient } from '../bots/model';
import type { AppRoute } from '../routing/routes';
import { TreeRow } from '../shell/TreeRow';
import { Tree } from '../ui/Tree';
import { IconRefreshOutline16 } from '../ui/icons';
import '../shell/Tree.css';
import { Button } from '../ui/Button';
import { Alert } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import { compactRecordDate, GatewayRecordMeta } from './GatewayRecordMeta';

export function GatewayConsumers({
  client,
  selected,
  viewer,
  onNavigate,
}: {
  readonly client: BotClient;
  readonly selected?: string;
  readonly viewer?: string;
  readonly onNavigate: (route: AppRoute) => void;
}) {
  const { items, next, busy, error, errorRevision, refresh, loadMore } = useGatewayConsumers(
    client,
    viewer,
  );
  return (
    <section className="gateway-sidebar" aria-label="Consumers">
      <div className="gateway-sidebar__heading">
        <button
          type="button"
          className="navigation-filters__toggle"
          disabled={busy}
          onClick={refresh}
          aria-label="Refresh consumers"
          title="Refresh consumers"
        >
          <IconRefreshOutline16 />
        </button>
      </div>
      {error ? (
        <Alert
          tone="error"
          live={false}
          actions={
            <Button variant="outline" size="sm" onClick={refresh}>
              Try again
            </Button>
          }
        >
          <AsyncStatus as="span" live="assertive">
            <span key={errorRevision}>{error}</span>
          </AsyncStatus>
        </Alert>
      ) : null}
      {busy && items.length === 0 ? (
        <AsyncStatus kind="loading" message="Loading consumers…" />
      ) : null}
      {!busy && !error && items.length === 0 ? (
        <AsyncStatus kind="empty" className="gateway-sidebar__empty" message="No consumers yet." />
      ) : null}
      <Tree
        className="agent-navigation"
        aria-label="Consumers"
        selectedKey={selected === undefined ? undefined : 'consumer:' + selected}
      >
        {items.map((item) => (
          <TreeRow
            key={item.bot_id}
            nodeId={`consumer:${item.bot_id}`}
            level={1}
            layout="line"
            label={item.name}
            description={`Created ${compactRecordDate(item.created_at)}`}
            icon={null}
            selected={selected === item.bot_id}
            onNavigate={onNavigate}
            onActivate={() => onNavigate({ kind: 'bot', botId: item.bot_id })}
            meta={<GatewayRecordMeta compact createdAt={item.created_at} owner={item.owner} />}
          />
        ))}
      </Tree>
      {next ? (
        <Button variant="outline" size="sm" disabled={busy} onClick={loadMore}>
          Load more consumers
        </Button>
      ) : null}
    </section>
  );
}

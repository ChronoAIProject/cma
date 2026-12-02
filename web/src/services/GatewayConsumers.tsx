import { useContext, useEffect, useState } from 'react';
import type { Bot } from '@cma/client';
import type { BotClient } from '../bots/model';
import type { AppRoute } from '../routing/routes';
import { TreeRow } from '../shell/TreeRow';
import { keyboardNavigation } from '../shell/treePresentation';
import { IconRefreshOutline16 } from '../ui/icons';
import '../shell/Tree.css';
import { Button } from '../ui/Button';
import { Alert } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import { GatewayRecordMeta } from './GatewayRecordMeta';
import { QueryIdentity, runQueryRead } from '../data/queryIdentity';

export function GatewayConsumers({
  client,
  selected,
  onNavigate,
}: {
  readonly client: BotClient;
  readonly selected?: string;
  readonly onNavigate: (route: AppRoute) => void;
}) {
  const authority = useContext(QueryIdentity);
  const [storedItems, setItems] = useState<readonly Bot[]>([]);
  const [cursor, setCursor] = useState<string>();
  const [next, setNext] = useState<string>();
  const [revision, setRevision] = useState(0);
  const [errorRevision, setErrorRevision] = useState(0);
  const [storedError, setError] = useState<string>();
  const [loading, setBusy] = useState(true);
  const items = authority.ready ? storedItems : [];
  const error = authority.ready ? storedError : undefined;
  const busy = !authority.ready || loading;
  useEffect(() => {
    if (!authority.ready) return;
    const controller = new AbortController();
    void runQueryRead(authority, controller.signal, (signal) =>
      client.bots.list({ after: cursor, limit: 50, signal }),
    )
      .then((page) => {
        if (controller.signal.aborted || !authority.canRead()) return;
        setItems((previous) =>
          cursor
            ? [...new Map([...previous, ...page.items].map((item) => [item.bot_id, item])).values()]
            : page.items,
        );
        setNext(page.next_after ?? undefined);
        setError(undefined);
      })
      .catch((cause: unknown) => {
        if (!controller.signal.aborted && authority.canRead()) {
          setError(cause instanceof Error ? cause.message : 'Consumers could not be loaded.');
          setErrorRevision((previous) => previous + 1);
        }
      })
      .finally(() => {
        if (!controller.signal.aborted && authority.canRead()) setBusy(false);
      });
    return () => controller.abort();
  }, [authority, client, cursor, revision]);
  const refresh = () => {
    if (!authority.canRead()) return;
    setBusy(true);
    setCursor(undefined);
    setRevision((value) => value + 1);
  };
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
        <Alert tone="error" live={false} actions={<Button onClick={refresh}>Try again</Button>}>
          <AsyncStatus kind="error" as="span" message={error} revision={errorRevision} />
        </Alert>
      ) : null}
      {busy && items.length === 0 ? (
        <AsyncStatus kind="loading" message="Loading consumers…" />
      ) : null}
      {!busy && !error && items.length === 0 ? (
        <AsyncStatus kind="empty" className="gateway-sidebar__empty" message="No consumers yet." />
      ) : null}
      <div
        className="agent-navigation"
        role="tree"
        aria-label="Consumers"
        onKeyDown={keyboardNavigation}
      >
        {items.map((item) => (
          <TreeRow
            key={item.bot_id}
            nodeId={`consumer:${item.bot_id}`}
            level={1}
            layout="line"
            label={item.name}
            icon={null}
            selected={selected === item.bot_id}
            onNavigate={onNavigate}
            onActivate={() => onNavigate({ kind: 'bot', botId: item.bot_id })}
            meta={<GatewayRecordMeta compact createdAt={item.created_at} owner={item.owner} />}
          />
        ))}
      </div>
      {authority.ready && next ? (
        <Button
          disabled={busy}
          onClick={() => {
            setBusy(true);
            setCursor(next);
          }}
        >
          Load more consumers
        </Button>
      ) : null}
    </section>
  );
}

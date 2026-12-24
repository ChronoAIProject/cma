import { Picker } from '../ui/Picker';
import { Presence } from '../ui/Presence';
import { useRef, useState } from 'react';
import { usePublisherPages, usePublisherRead } from '../data/publisherReads';
import type { TriggerDocument } from '@cma/client';
import { routePath, type AppRoute } from '../routing/routes';
import { Alert } from '../ui/Alert';
import { Badge } from '../ui/Badge';
import { Button } from '../ui/Button';
import { PageHeader } from '../ui/PageHeader';
import { SkeletonRows } from '../ui/Skeleton';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { IconPlusOutline16, IconRefreshOutline16, IconCodeOutline16 } from '../ui/icons';
import type { TriggerPublisherClient } from './client';
import { EmbedPanel } from './EmbedPanel';
import { AVAILABILITY } from './model';
import { TriggerWizard } from './TriggerWizard';
import { newTriggerIntent } from './wizardForm';
import { requestNavigation } from '../routing/navigationGuard';
import { clearTriggerCreateBinding } from '../state/triggerCreateRecovery';
import { loadTriggerCreate } from './useTriggerCreateRecovery';
import './Publisher.css';
import '../profiles/ProfileControls.css';

interface PublisherPageProps {
  readonly client: TriggerPublisherClient;
  readonly owner: string;
  readonly triggerId?: string;
  readonly view?: 'wizard' | 'embed';
  readonly onNavigate: (route: AppRoute) => void;
}

export function TriggerPublisherPage(props: PublisherPageProps) {
  const [previousId, setPreviousId] = useState(props.triggerId);
  const [arrival, setArrival] = useState<{ id: string; step: number }>();
  if (previousId !== props.triggerId) {
    setPreviousId(props.triggerId);
    if (arrival?.id !== props.triggerId) setArrival(undefined);
  }
  return (
    <PublisherEditor
      key={JSON.stringify([props.owner, props.triggerId])}
      {...props}
      arrivalStep={arrival?.id === props.triggerId ? (arrival?.step ?? 0) : 0}
      onFirstSave={(id, step) => setArrival({ id, step })}
    />
  );
}

function PublisherEditor({
  client,
  owner,
  triggerId,
  view = 'wizard',
  onNavigate,
  arrivalStep,
  onFirstSave,
}: PublisherPageProps & {
  readonly arrivalStep: number;
  readonly onFirstSave: (id: string, step: number) => void;
}) {
  const [readResult, setReadResult] = useState<{
    readonly key: string;
    readonly document: TriggerDocument;
  }>();
  const [edits, setEdits] = useState<{
    readonly key: string;
    readonly items: readonly TriggerDocument[];
  }>();
  const [reload, setReload] = useState(0);
  const [listReload, setListReload] = useState(0);
  const [newVersion, setNewVersion] = useState(0);
  const [binding, setBinding] = useState(() =>
    triggerId === undefined ? loadTriggerCreate(owner)?.binding : undefined,
  );
  const [bindingFailure, setBindingFailure] = useState(false);
  const discard = useRef<(() => void) | undefined>(undefined);
  const [initialStep, setInitialStep] = useState(binding?.step ?? arrivalStep);
  const [locked, setLocked] = useState(false);
  const documentId = triggerId ?? binding?.id;
  const detail = usePublisherRead(
    client,
    ['detail', owner, documentId ?? null, reload],
    documentId === undefined ? undefined : (signal) => client.triggers.read(documentId, { signal }),
  );
  const list = usePublisherPages(
    client,
    ['list', owner, listReload],
    (cursor, signal) => client.triggers.list({ cursor, signal }),
    (item) => item.id,
  );
  const requestKey = JSON.stringify([detail.authorityKey, owner, documentId, reload]);
  const listKey = JSON.stringify([detail.authorityKey, owner, listReload]);
  const localItems = detail.active && edits?.key === listKey ? edits.items : [];
  const items = [
    ...localItems,
    ...list.items.filter((item) => !localItems.some((edit) => edit.id === item.id)),
  ];
  const document =
    detail.active && readResult?.key === requestKey ? readResult.document : detail.data;
  // A new draft has no detail read. Rechecking the session must not remount
  // the wizard and move focus back to its first step.
  const loading =
    documentId !== undefined && (!detail.active || (document === undefined && !detail.failed));
  const listLoading = list.loading;
  const listFailure = list.failed;
  const failure = document === undefined && detail.failed;
  const updateDocument = (value: TriggerDocument) => {
    setReadResult({ key: requestKey, document: value });
    setEdits((previous) => ({
      key: listKey,
      items: [
        value,
        ...(previous?.key === listKey ? previous.items.filter((item) => item.id !== value.id) : []),
      ],
    }));
  };
  const navigate = (id: string) => {
    if (locked) return;
    setInitialStep(0);
    onNavigate(
      id === ''
        ? { kind: 'triggers' }
        : {
            kind:
              (items.find((item) => item.id === id)?.revision_count ?? 0) > 0
                ? 'trigger_embed'
                : 'trigger',
            triggerId: id,
          },
    );
  };
  const releaseBinding = () => {
    try {
      clearTriggerCreateBinding(owner);
      setBinding(undefined);
      setBindingFailure(false);
      return true;
    } catch {
      console.warn('Could not clear the saved Trigger association from tab storage.');
      setBindingFailure(true);
      return false;
    }
  };
  const selectedId = document?.id ?? documentId ?? '';
  const selected = items.find((item) => item.id === selectedId) ?? document;
  const currentTitle =
    selected?.draft.presentation.title ?? (selectedId === '' ? 'New Trigger' : 'Trigger');
  useDocumentTitle(selectedId === '' ? 'Triggers' : currentTitle);
  return (
    <section className="trigger-publisher" aria-labelledby="trigger-publisher-title">
      <div className="trigger-publisher__header">
        <PageHeader
          breadcrumb={[
            {
              label: 'Triggers',
              href: routePath({ kind: 'triggers' }),
              onSelect: locked ? undefined : () => navigate(''),
            },
            { label: currentTitle },
          ]}
          title="Triggers"
          headingId="trigger-publisher-title"
          badge={selected === undefined ? undefined : <TriggerBadge document={selected} live />}
          description="A Trigger is a button that brings each visitor to an Agent of their own."
          actions={
            <Button
              variant="primary"
              icon={<IconPlusOutline16 />}
              disabled={locked}
              onClick={() => {
                if (triggerId !== undefined) navigate('');
                // The address stays. Only the form is asked whether it may start again.
                else
                  requestNavigation({ url: window.location.href, state: newTriggerIntent }, () => {
                    discard.current?.();
                    if (!releaseBinding()) return;
                    setReadResult(undefined);
                    setNewVersion((value) => value + 1);
                    setInitialStep(0);
                  });
              }}
            >
              New Trigger
            </Button>
          }
        />
      </div>
      {bindingFailure && (
        <Alert tone="error">
          Tab storage could not be cleared. Try starting a new Trigger again.
        </Alert>
      )}
      <div className="trigger-publisher__body">
        <nav className="trigger-rail" aria-label="Your Triggers" aria-busy={listLoading}>
          <label className="trigger-rail__mobile">
            <span>Your Triggers</span>
            <Picker
              label="Your Triggers"
              value={selectedId}
              disabled={locked}
              onChange={(choice) => navigate(choice)}
              options={[
                { value: '', label: 'New Trigger' },
                ...items.map((item) => ({
                  value: item.id,
                  label: `${item.draft.presentation.title} / ${AVAILABILITY[item.availability].label}`,
                })),
              ]}
            />
          </label>
          <ul>
            {items.map((item) => (
              <li key={item.id}>
                <a
                  href={routePath({
                    kind: item.revision_count > 0 ? 'trigger_embed' : 'trigger',
                    triggerId: item.id,
                  })}
                  aria-current={selectedId === item.id ? 'page' : undefined}
                  aria-disabled={locked}
                  onClick={(event) => {
                    if (locked) {
                      event.preventDefault();
                      return;
                    }
                    if (
                      event.button === 0 &&
                      !event.metaKey &&
                      !event.ctrlKey &&
                      !event.shiftKey &&
                      !event.altKey
                    ) {
                      event.preventDefault();
                      navigate(item.id);
                    }
                  }}
                >
                  <strong>{item.draft.presentation.title}</strong>
                  <span className="trigger-rail__meta">
                    <TriggerBadge document={item} />
                    <code>{item.public_id?.slice(0, 12) ?? 'Not published'}</code>
                  </span>
                </a>
              </li>
            ))}
            {listLoading ? (
              <li>
                <SkeletonRows label="Loading Triggers" />
              </li>
            ) : null}
          </ul>
          <Presence>
            {listFailure ? (
              <Alert
                tone="error"
                actions={
                  <Button
                    variant="outline"
                    size="sm"
                    icon={<IconRefreshOutline16 />}
                    disabled={listLoading}
                    onClick={() => setListReload((value) => value + 1)}
                  >
                    Try again
                  </Button>
                }
              >
                Triggers could not be loaded.
              </Alert>
            ) : null}
          </Presence>
          {!list.hasMore ? null : (
            <div className="trigger-rail__more">
              <Button
                variant="outline"
                size="sm"
                disabled={listLoading}
                onClick={() => void list.more()}
              >
                Load more
              </Button>
            </div>
          )}
        </nav>
        <div className="trigger-publisher__editor">
          {view !== 'embed' && document !== undefined && document.revision_count > 0 ? (
            <div className="trigger-section-heading">
              <Button
                variant="outline"
                size="sm"
                icon={<IconCodeOutline16 />}
                disabled={locked}
                onClick={() => onNavigate({ kind: 'trigger_embed', triggerId: document.id })}
              >
                Get embed code
              </Button>
            </div>
          ) : null}
          <>
            {loading ? (
              <SkeletonRows label="Loading Trigger" />
            ) : failure ? null : view === 'embed' && document !== undefined ? (
              <EmbedPanel
                client={client}
                document={document}
                onManageSources={() => {
                  setInitialStep(3);
                  onNavigate({ kind: 'trigger', triggerId: document.id });
                }}
                onEdit={() => {
                  setInitialStep(0);
                  onNavigate({ kind: 'trigger', triggerId: document.id });
                }}
              />
            ) : (
              <TriggerWizard
                key={triggerId ?? `new:${String(newVersion)}`}
                client={client}
                owner={owner}
                commandKey={triggerId === undefined ? 'new' : `trigger:${triggerId}`}
                document={document}
                binding={binding}
                initialStep={initialStep}
                onChange={updateDocument}
                onLock={setLocked}
                registerDiscard={(callback) => {
                  discard.current = callback;
                }}
                onSaved={(value, savedStep) => {
                  if (triggerId === undefined) {
                    releaseBinding();
                    onFirstSave(value.id, savedStep);
                    onNavigate({ kind: 'trigger', triggerId: value.id });
                  }
                }}
                onPublished={(value) => {
                  if (triggerId === undefined) releaseBinding();
                  updateDocument(value);
                  onNavigate({ kind: 'trigger_embed', triggerId: value.id });
                }}
              />
            )}
            <Presence>
              {loading ? null : failure ? (
                <Alert
                  tone="error"
                  actions={
                    <Button
                      variant="outline"
                      size="sm"
                      icon={<IconRefreshOutline16 />}
                      onClick={() => setReload((value) => value + 1)}
                    >
                      Try again
                    </Button>
                  }
                >
                  This Trigger could not be loaded.
                </Alert>
              ) : null}
            </Presence>
          </>
        </div>
      </div>
    </section>
  );
}

function TriggerBadge({
  document,
  live = false,
}: {
  readonly document: TriggerDocument;
  readonly live?: boolean;
}) {
  const { label, tone } = AVAILABILITY[document.availability];
  return (
    <Badge tone={tone} live={live}>
      {label}
    </Badge>
  );
}

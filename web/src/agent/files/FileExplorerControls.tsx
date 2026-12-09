import { useCallback, useRef, useState, type ComponentProps, type ReactNode } from 'react';
import { usePresenceExiting } from '../../ui/Presence';
import { useFocusRecovery } from '../../ui/focus/useFocusRecovery';
import { FileCreateForm } from './FileCreateForm';
import { FileExplorerAlerts } from './FileExplorerFrame';
import { FileToolbar } from './FileToolbar';

type CreateKind = ComponentProps<typeof FileCreateForm>['kind'];

export function FileExplorerControls({
  toolbar,
  alerts,
  creation,
  children,
}: {
  readonly toolbar: Omit<
    ComponentProps<typeof FileToolbar>,
    'feedbackRef' | 'newFileRef' | 'newFolderRef'
  >;
  readonly alerts: Omit<ComponentProps<typeof FileExplorerAlerts>, 'errorRef' | 'noticeRef'>;
  readonly creation?: Omit<ComponentProps<typeof FileCreateForm>, 'ref' | 'renameFrom'>;
  readonly children: ReactNode;
}) {
  const rootRef = useRef<HTMLDivElement>(null);
  const feedbackRef = useRef<HTMLElement>(null);
  const attachFeedback = useCallback((element: HTMLElement | null) => {
    feedbackRef.current = element;
  }, []);
  const newFileRef = useRef<HTMLButtonElement>(null);
  const newFolderRef = useRef<HTMLButtonElement>(null);
  const [lastCreate, setLastCreate] = useState<CreateKind>('file');
  const active = !usePresenceExiting();
  const creationFallback =
    toolbar.busy || toolbar.blockReason !== undefined
      ? feedbackRef
      : lastCreate === 'file'
        ? newFileRef
        : newFolderRef;
  const form = useFocusRecovery({
    rootRef,
    active,
    keys: creation ? ['create'] : [],
    fallbackRef: creationFallback,
  });
  const error = useFocusRecovery({
    rootRef,
    active,
    keys: alerts.error ? ['error'] : [],
    fallbackRef: feedbackRef,
  });
  const notice = useFocusRecovery({
    rootRef,
    active,
    keys: alerts.notice ? ['notice'] : [],
    fallbackRef: feedbackRef,
  });
  return (
    <div ref={rootRef} tabIndex={-1} className="agent-files__controls">
      <FileToolbar
        {...toolbar}
        onCreate={(kind) => {
          setLastCreate(kind);
          toolbar.onCreate(kind);
        }}
        feedbackRef={attachFeedback}
        newFileRef={newFileRef}
        newFolderRef={newFolderRef}
      />
      <FileExplorerAlerts
        {...alerts}
        errorRef={error.itemRef('error')}
        noticeRef={notice.itemRef('notice')}
      />
      {children}
      {creation ? (
        <FileCreateForm key={creation.kind} {...creation} ref={form.itemRef('create')} />
      ) : null}
    </div>
  );
}

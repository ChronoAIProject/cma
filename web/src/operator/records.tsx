import { type ReactNode, type Ref } from 'react';
import { Presence } from '../ui/Presence';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { ActionButton } from '../ui/actions/ActionButton';
import type { AsyncActionHandle } from '../ui/actions/types';
import {
  IconChevronLeftOutline14,
  IconChevronRightOutline14,
  IconRefreshOutline16,
} from '../ui/icons';
import type { OperatorFailure } from '../data/operator/failure';
import styles from './ActivityRecords.module.css';

export function FailureNotice({ failure }: { readonly failure?: OperatorFailure }) {
  return (
    <Presence>
      {failure === undefined ? null : (
        <Alert tone="error" title={failure.message}>
          {failure.field === undefined &&
          failure.code === undefined &&
          failure.requestId === undefined ? undefined : (
            <>
              {failure.field === undefined ? null : (
                <p>
                  Field: <code>{failure.field}</code>
                </p>
              )}
              {failure.code === undefined ? null : <code>{failure.code}</code>}
              {failure.requestId === undefined ? null : (
                <p>
                  Request <code>{failure.requestId}</code>
                </p>
              )}
            </>
          )}
        </Alert>
      )}
    </Presence>
  );
}

export function RecordControls({
  loading,
  refresh,
  previous,
  next,
  position,
  refreshRef,
}: {
  readonly loading: boolean;
  readonly refresh: AsyncActionHandle;
  readonly previous?: () => void;
  readonly next?: () => void;
  readonly position?: ReactNode;
  readonly refreshRef?: Ref<HTMLButtonElement>;
}) {
  return (
    <div className="operator-actions">
      <ActionButton
        variant="outline"
        action={refresh}
        ref={refreshRef}
        placement={styles.refreshPlacement}
        size="sm"
        icon={<IconRefreshOutline16 />}
        showPendingLabel
      >
        Refresh records
      </ActionButton>
      <PageButton
        label="Previous page"
        icon={<IconChevronLeftOutline14 />}
        navigate={loading ? undefined : previous}
      />
      <PageButton
        label="Next page"
        icon={<IconChevronRightOutline14 />}
        navigate={loading ? undefined : next}
      />
      <div className={styles.position}>{position}</div>
    </div>
  );
}

function PageButton({
  label,
  icon,
  navigate,
}: {
  readonly label: string;
  readonly icon: ReactNode;
  readonly navigate?: () => void;
}) {
  const unavailable = navigate === undefined;
  return (
    <Button
      variant="outline"
      size="sm"
      aria-label={label}
      title={label}
      icon={icon}
      // Keep existing focus while skipping unavailable controls in the tab order.
      aria-disabled={unavailable || undefined}
      tabIndex={unavailable ? -1 : undefined}
      onClick={navigate}
    />
  );
}

export function Timestamp({ value }: { readonly value: string }) {
  const date = new Date(value);
  return (
    <time dateTime={value} title={value}>
      {Number.isNaN(date.valueOf())
        ? value
        : date.toLocaleString('en-SG', {
            timeZone: 'Asia/Singapore',
            dateStyle: 'medium',
            timeStyle: 'medium',
          })}
    </time>
  );
}

export function stateWord(value: string): string {
  return value.replaceAll('_', ' ');
}

import styles from './catalogue.module.css';
import { useEffect, useState } from 'react';
import { invalidateToasts, publishToast, setToastScope } from '../state/toasts';
import { Alert, type AlertTone } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Badge, StatusBadge } from '../ui/Badge';
import { Button } from '../ui/Button';
import { CommandFeedback } from '../ui/CommandFeedback';
import { PageHeader, PageHeaderChip } from '../ui/PageHeader';
import { Presence } from '../ui/Presence';
import { RetryButton } from '../ui/RetryButton';
import { ShellLoading, Skeleton, SkeletonRows } from '../ui/Skeleton';
import { StateDot, type StateDotState } from '../ui/StateDot';
import { Table, TableActions, TableCell, TableNote } from '../ui/Table';
import { ToastRegion } from '../ui/ToastRegion';
import { ServiceBrandIcon } from '../ui/icons/brands/ServiceBrandIcon';
import { DocumentTitleScope, useDocumentTitle } from '../ui/useDocumentTitle';
import type { StatusTone } from '../vocabulary/status';
import { Sample, type Example } from './example';

const alertTones: readonly AlertTone[] = ['info', 'success', 'warning', 'error'];
const badgeTones: readonly StatusTone[] = ['active', 'neutral', 'warning', 'error', 'muted'];
const dotStates: readonly StateDotState[] = ['done', 'neutral', 'warning', 'ongoing', 'error'];

function PresenceExample() {
  const [visible, setVisible] = useState(true);
  return (
    <Sample state="Visible, exiting, and hidden">
      <Button onClick={() => setVisible(!visible)}>
        {visible ? 'Hide notice' : 'Show notice'}
      </Button>
      <Presence>{visible && <Alert tone="info" title="Sample notice" />}</Presence>
    </Sample>
  );
}

function AsyncStatusExample() {
  const [announcement, setAnnouncement] = useState(0);
  return (
    <Sample state="Empty">
      <Button onClick={() => setAnnouncement((value) => value + 1)}>
        Announce sample empty state
      </Button>
      {announcement > 0 && (
        <AsyncStatus kind="empty" message="No sample items" revision={announcement} />
      )}
    </Sample>
  );
}

const toastScope = {
  viewerId: null,
  authEpoch: 0,
  resource: 'catalogue:notification',
  stateRevision: 'example',
};

function ToastRegionExample() {
  useEffect(() => () => invalidateToasts(toastScope), []);

  function showNotification() {
    invalidateToasts(toastScope);
    setToastScope(toastScope);
    publishToast({
      id: 'catalogue-notification',
      scope: toastScope,
      tone: 'success',
      message: 'Sample saved.',
    });
  }

  return (
    <Sample state="Success notification">
      <Button onClick={showNotification}>Show sample notification</Button>
      <ToastRegion />
    </Sample>
  );
}

const stateColumn = { header: 'State' };
const columns = [{ header: 'Item' }, stateColumn];

function TableExample() {
  const [ascending, setAscending] = useState(true);
  const items = ascending ? ['Draft', 'Review'] : ['Review', 'Draft'];
  return (
    <>
      <Sample state="Populated and sortable">
        <Table
          label="Sample items"
          columns={[
            {
              header: 'Item',
              sort: ascending ? 'ascending' : 'descending',
              onSort: () => setAscending(!ascending),
            },
            stateColumn,
          ]}
          actions="Item actions"
        >
          {items.map((item) => (
            <tr key={item}>
              <TableCell>{item}</TableCell>
              <TableCell>
                <Badge tone="neutral">Open</Badge>
              </TableCell>
              <TableActions>
                <Button size="sm" disabled={item === 'Draft'}>
                  Edit {item}
                </Button>
              </TableActions>
            </tr>
          ))}
          <TableNote>
            <Alert live={false} tone="error" title="The sample draft failed validation" />
          </TableNote>
        </Table>
      </Sample>
      <Sample state="Loading">
        <Table
          label="Loading sample items"
          columns={columns}
          loading
          loadingLabel="Loading items"
        />
      </Sample>
      <Sample state="Empty">
        <Table label="Empty sample list" columns={[{ header: 'Item' }]} empty="No items yet" />
      </Sample>
    </>
  );
}

function SampleTitle({ title }: { readonly title: string }) {
  useDocumentTitle(title, 'task');
  return null;
}

function TitleExample() {
  const [visible, setVisible] = useState(false);
  return (
    <Sample state="Visible and inactive">
      <Button onClick={() => setVisible(!visible)}>Toggle sample title</Button>
      <DocumentTitleScope visible={visible}>
        <SampleTitle title="Sample title" />
      </DocumentTitleScope>
      <DocumentTitleScope visible={!visible}>
        <SampleTitle title="Component catalogue" />
      </DocumentTitleScope>
    </Sample>
  );
}

function RetryButtonExample() {
  const [retryAt] = useState(() => Date.now() + 60 * 60_000);
  return (
    <>
      <Sample state="Ready">
        <RetryButton subject="sample item" onRetry={() => undefined} working={false} />
        <RetryButton
          subject="sample request"
          label="Check status"
          onRetry={() => undefined}
          working={false}
        />
      </Sample>
      <Sample state="Waiting for the time the server stated">
        <RetryButton
          subject="sample list"
          onRetry={() => undefined}
          working={false}
          retryAt={retryAt}
        />
      </Sample>
      <Sample state="Working after a press">
        <RetryButton subject="slow sample" onRetry={() => undefined} working />
      </Sample>
    </>
  );
}

const lookedOnce = {
  state: 'uncertain',
  message:
    'There is no sign yet that the sample was created. Trying again repeats the same request, so this cannot happen twice. Look at the list of samples before you start again. The result can take a few minutes to appear.',
} as const;

/** The second button appears while a person may still be pressing the first one. */
function OpenQuestionExample() {
  const [step, setStep] = useState<'asked' | 'looked' | 'ended'>('asked');
  const subject = 'sample command';
  const steps = {
    asked: {
      state: 'uncertain',
      message:
        'No answer arrived, so it is not clear whether the sample was created. Check the status before you try again.',
      check: () => setStep('looked'),
    },
    looked: { ...lookedOnce, repeat: () => undefined, restart: () => setStep('ended') },
    ended: { state: 'idle', message: 'You can start again now.' },
  } as const;
  return <CommandFeedback command={{ subject, ...steps[step] }} />;
}

function CommandFeedbackExample() {
  const subject = 'sample command';
  return (
    <>
      <Sample state="Refused, so nothing changed">
        {/* A result takes a lost focus. This one must not take it when the catalogue opens. */}
        <div inert>
          <CommandFeedback
            command={{ subject, state: 'refused', message: 'This name is already in use.' }}
          />
        </div>
      </Sample>
      <Sample state="No answer, so it may have happened">
        <OpenQuestionExample />
      </Sample>
      <Sample state="One look found nothing, so a person can also start again">
        <CommandFeedback
          command={{
            subject: 'sample request',
            ...lookedOnce,
            repeat: () => undefined,
            restart: () => undefined,
          }}
        />
      </Sample>
      <Sample state="Nothing can tell any more, so a person has to look">
        <CommandFeedback
          command={{
            subject: 'sample record',
            state: 'uncertain',
            message:
              'CMA can no longer tell what became of this request, so it is not clear whether the sample was created. Look at the list of samples before you start again. The result can take a few minutes to appear.',
            restart: () => undefined,
          }}
        />
      </Sample>
      <Sample state="Confirmed by a check">
        <div inert>
          <CommandFeedback
            command={{ subject, state: 'done', message: 'The sample was created.' }}
          />
        </div>
      </Sample>
    </>
  );
}

export const feedbackExamples: readonly Example[] = [
  { name: 'ToastRegion', render: ToastRegionExample },
  {
    name: 'Alert',
    render: () => (
      <Sample state="Info, success, warning, and error">
        {alertTones.map((tone) => (
          <Alert key={tone} live={false} tone={tone} title={tone}>
            Sample feedback message.
          </Alert>
        ))}
      </Sample>
    ),
  },
  {
    name: 'Badge',
    render: () => (
      <Sample state="Active, neutral, warning, error, and muted">
        {badgeTones.map((tone) => (
          <Badge key={tone} tone={tone}>
            {tone}
          </Badge>
        ))}
      </Sample>
    ),
  },
  {
    name: 'StatusBadge',
    render: () => (
      <Sample state="Resource status">
        <StatusBadge status="working" />
        <StatusBadge status="ready" />
        <StatusBadge status="waiting_approval" />
        <StatusBadge status="paused" />
        <StatusBadge status="failed" />
      </Sample>
    ),
  },
  {
    name: 'StateDot',
    render: () => (
      <Sample state="Done, neutral, warning, ongoing, and error">
        {dotStates.map((state) => (
          <span className={styles['catalogue-row']} key={state}>
            <StateDot state={state} />
            {state}
          </span>
        ))}
      </Sample>
    ),
  },
  {
    name: 'ServiceBrandIcon',
    render: () => (
      <Sample state="Known, renamed, and unmapped services">
        <span className={styles['catalogue-row']}>
          <ServiceBrandIcon serviceId="api-github" label="GitHub" /> GitHub
        </span>
        <span className={styles['catalogue-row']}>
          <ServiceBrandIcon serviceId="api-github" label="Engineering repositories" /> Engineering
          repositories
        </span>
        <span className={styles['catalogue-row']}>
          <ServiceBrandIcon serviceId="custom-analytics" label="Acme Insights" /> Acme Insights
        </span>
      </Sample>
    ),
  },
  {
    name: 'Skeleton',
    render: () => (
      <Sample state="Loading">
        <Skeleton width="70%" />
      </Sample>
    ),
  },
  {
    name: 'SkeletonRows',
    render: () => (
      <Sample state="Loading">
        <SkeletonRows label="Loading sample records" />
      </Sample>
    ),
  },
  {
    name: 'ShellLoading',
    render: () => (
      <Sample state="Loading">
        <ShellLoading label="Loading sample workspace" />
      </Sample>
    ),
  },
  { name: 'AsyncStatus', render: AsyncStatusExample },
  { name: 'Presence', render: PresenceExample },
  { name: 'RetryButton', render: RetryButtonExample },
  { name: 'CommandFeedback', render: CommandFeedbackExample },
  {
    name: 'PageHeader',
    alsoCovers: ['PageHeaderChip'],
    render: () => (
      <Sample state="Breadcrumb, status, and actions">
        <PageHeader
          title="Sample workspace"
          breadcrumb={[{ label: 'Catalogue', href: '#PageHeader' }, { label: 'Sample workspace' }]}
          description="Workspace details and actions."
          badge={<Badge tone="neutral">Ready</Badge>}
          meta={<PageHeaderChip>main</PageHeaderChip>}
          actions={
            <Button size="sm" variant="primary">
              Open
            </Button>
          }
        />
      </Sample>
    ),
  },
  { name: 'Table', render: TableExample },
  {
    name: 'TableCell',
    render: () => (
      <Table
        label="Cell alignment"
        columns={[{ header: 'Name' }, { header: 'Reference', align: 'end' }]}
      >
        <tr>
          <TableCell>Sample record</TableCell>
          <TableCell mono align="end">
            sample-01
          </TableCell>
        </tr>
      </Table>
    ),
  },
  {
    name: 'TableActions',
    render: () => (
      <Table label="Row actions" columns={columns} actions="Actions">
        <tr>
          <TableCell>Sample record</TableCell>
          <TableCell>Pending</TableCell>
          <TableActions>
            <Button size="sm">Review</Button>
            <Button size="sm" disabled>
              Publish
            </Button>
          </TableActions>
        </tr>
      </Table>
    ),
  },
  {
    name: 'TableNote',
    render: () => (
      <Table label="Row feedback" columns={columns}>
        <tr>
          <TableCell>Sample record</TableCell>
          <TableCell>Pending</TableCell>
        </tr>
        <TableNote>Changes are awaiting review.</TableNote>
      </Table>
    ),
  },
  { name: 'DocumentTitleScope', render: TitleExample },
];

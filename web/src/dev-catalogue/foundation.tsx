import { useState } from 'react';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { Card } from '../ui/Card';
import { Checkbox } from '../ui/Checkbox';
import { EmptyState } from '../ui/EmptyState';
import { ListRow } from '../ui/ListRow';
import { PageShell } from '../ui/PageShell';
import { Section } from '../ui/Section';
import { SkeletonRows } from '../ui/Skeleton';
import { Switch } from '../ui/Switch';
import { Textarea } from '../ui/Textarea';
import { IconFolderOpenOutline16, IconPlusOutline16 } from '../ui/icons';
import styles from './catalogue.module.css';
import { type Example, Sample } from './example';

const taskStates = ['Loading', 'Ready', 'Empty', 'Error', 'Refresh'] as const;
type TaskState = (typeof taskStates)[number];

const environmentFixture = {
  id: 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
  name: 'agent-internal-environment',
  displayName: 'Research workspace',
  protocol: 'AG-UI',
  workspace: { id: 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', displayName: 'Project workspace' },
};

const taskFixtures = [
  {
    id: 'cccccccccccccccccccccccccccccccc',
    displayName: 'Review the project notes',
    status: 'Finished · Moments ago',
  },
  {
    id: 'dddddddddddddddddddddddddddddddd',
    displayName: 'Prepare a summary for the team',
    status: 'In progress',
  },
];

const taskListFailure = {
  code: 'tasks-unavailable',
  detail: `RAW_REVIEW_ERROR · ${environmentFixture.protocol} · ${environmentFixture.id}`,
} as const;

function TaskSlot({ state, onRetry }: { readonly state: TaskState; readonly onRetry: () => void }) {
  const failure = state === 'Error' ? taskListFailure : undefined;
  return (
    <Card layout="list" placement={styles['catalogue-task-slot']}>
      {state === 'Loading' && (
        <div className={styles['catalogue-load-body']}>
          <SkeletonRows rows={2} label="Loading tasks" />
        </div>
      )}
      {state === 'Empty' && (
        <EmptyState
          title="No tasks yet"
          description="Start a task when you’re ready."
          action={
            <Button size="responsive" onClick={onRetry}>
              New task
            </Button>
          }
        />
      )}
      {failure?.code === 'tasks-unavailable' && (
        <div className={styles['catalogue-error-body']}>
          <Alert
            tone="error"
            title="Couldn’t load tasks"
            actions={
              <Button size="responsive" onClick={onRetry}>
                Try again
              </Button>
            }
          />
        </div>
      )}
      {(state === 'Ready' || state === 'Refresh') &&
        taskFixtures.map((task) => (
          <ListRow
            key={task.id}
            title={task.displayName}
            description={task.status}
            href="#workspaces"
          />
        ))}
    </Card>
  );
}

export function FoundationPage({ catalogueHref }: { readonly catalogueHref: string }) {
  const [state, setState] = useState<TaskState>('Ready');
  const ready = () => setState('Ready');

  return (
    <main className={styles['catalogue-foundation']}>
      <PageShell
        title={environmentFixture.displayName}
        breadcrumb={[
          { label: 'Component catalogue', href: catalogueHref },
          { label: 'Environment' },
        ]}
        badge={<span className={styles['catalogue-foundation-badge']}>Running</span>}
        description="A workspace for reviewing project notes."
        actions={
          <Button size="responsive" variant="outline" onClick={ready}>
            New task
          </Button>
        }
      >
        <Section title="Tasks" description="In this environment">
          <TaskSlot state={state} onRetry={ready} />
        </Section>
        <div id="workspaces">
          <Section title="Workspaces">
            <Card layout="list">
              <ListRow
                leading={<IconFolderOpenOutline16 />}
                title={environmentFixture.workspace.displayName}
                description="Default workspace"
              />
            </Card>
          </Section>
        </div>
        <Section title="Task states">
          <div
            className={styles['catalogue-foundation-controls']}
            role="group"
            aria-label="Task states"
          >
            {taskStates.map((next) => (
              <Button
                key={next}
                size="responsive"
                aria-pressed={state === next}
                onClick={() => setState(next)}
              >
                {next}
              </Button>
            ))}
          </div>
        </Section>
      </PageShell>
    </main>
  );
}

function SwitchExample() {
  const [enabled, setEnabled] = useState(false);
  return (
    <Sample state="Off, on and disabled">
      <div className={styles['catalogue-foundation-fields']}>
        <Switch
          label="Activity updates"
          description="Show updates for tasks in this workspace."
          checked={enabled}
          onChange={setEnabled}
        />
        <Switch label="Workspace reminders" checked disabled onChange={() => undefined} />
      </div>
    </Sample>
  );
}

function CheckboxExample() {
  const [children, setChildren] = useState([true, false]);
  const all = children.every(Boolean);
  return (
    <Sample state="Mixed, checked, unchecked and disabled">
      <div className={styles['catalogue-foundation-fields']}>
        <Checkbox
          label="Include all tasks"
          checked={all}
          indeterminate={!all && children.some(Boolean)}
          onChange={(checked) => setChildren([checked, checked])}
        />
        {['Review the notes', 'Prepare the summary'].map((label, index) => (
          <Checkbox
            key={label}
            label={label}
            checked={children[index] ?? false}
            onChange={(checked) =>
              setChildren((current) => current.map((value, i) => (i === index ? checked : value)))
            }
          />
        ))}
        <Checkbox label="Archived tasks" checked={false} disabled onChange={() => undefined} />
      </div>
    </Sample>
  );
}

function TextareaExample() {
  const [draft, setDraft] = useState('');
  return (
    <Sample state="Empty, filled, invalid, read-only and disabled">
      <div
        className={`${styles['catalogue-foundation-fields']} ${styles['catalogue-textarea-example']}`}
      >
        <Textarea
          label="Task notes"
          value={draft}
          onChange={setDraft}
          description="Add context for the next person."
        />
        <Textarea
          label="Review summary"
          value={draft || 'Notes'}
          onChange={setDraft}
          error="Use a complete sentence."
          description="Summarize the result."
        />
        <Textarea label="Saved notes" value="The task is ready to review." readOnly />
        <Textarea label="Archived notes" value="" disabled />
      </div>
    </Sample>
  );
}

export const foundationExamples: readonly Example[] = [
  {
    name: 'PageShell',
    render: () => (
      <a
        href={
          '?view=environment&theme=' +
          (new URLSearchParams(window.location.search).get('theme') ?? 'light')
        }
      >
        Open the Environment example
      </a>
    ),
  },
  {
    name: 'Card',
    render: () => (
      <Sample state="Padded body and flush list">
        <Card>Project summary</Card>
        <Card layout="list">
          <ListRow title="Review the notes" />
          <ListRow title="Prepare the summary" />
        </Card>
      </Sample>
    ),
  },
  {
    name: 'Section',
    render: () => (
      <Section
        title="Project tasks"
        description="Two tasks"
        actions={
          <Button
            size="responsive"
            variant="outline"
            icon={<IconPlusOutline16 />}
            aria-label="Add task"
          />
        }
      >
        <Card>Review progress and updates here.</Card>
      </Section>
    ),
  },
  {
    name: 'ListRow',
    render: () => (
      <Card layout="list">
        <ListRow title="Static row" description="Review is complete." />
        <ListRow current title="Current task" href="#ListRow" />
        <ListRow
          title="A longer task title wraps when there is limited space"
          description="Ready to review"
          href="#Card"
          trailing={<Button size="responsive">Details</Button>}
        />
        <ListRow
          layout="stacked"
          title="Stacked row"
          description="Its actions sit underneath."
          trailing={<Button size="responsive">Choose version</Button>}
        />
      </Card>
    ),
  },
  {
    name: 'EmptyState',
    render: () => (
      <Card layout="list">
        <EmptyState title="No matching tasks" description="Try a different filter." />
        <EmptyState title="No tasks yet" action={<Button size="responsive">New task</Button>} />
      </Card>
    ),
  },
  { name: 'Switch', render: SwitchExample },
  { name: 'Checkbox', render: CheckboxExample },
  { name: 'Textarea', render: TextareaExample },
];

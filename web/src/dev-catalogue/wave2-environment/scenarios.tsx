import { useState } from 'react';
import type { AgentSkillsView } from '../../api/client';
import { CmaClientProvider } from '../../api/context';
import { SkillsSettings } from '../../agent/SkillsSettings';
import { SandboxAccess } from '../../sandbox/SandboxAccess';
import { SandboxMachine } from '../../sandbox/SandboxMachine';
import { SandboxOverview } from '../../sandbox/SandboxOverview';
import { SandboxWorkspaces } from '../../sandbox/SandboxWorkspaces';
import type { TreePermissions } from '../../shell/Tree';
import { AGENT_DETAIL, agentClient } from '../../test/agent';
import { sandboxFixture, workspaceFixture } from '../../test/hierarchy';
import { referenceClient } from '../../test/references';
import { Button } from '../../ui/Button';
import { PageShell } from '../../ui/PageShell';
import { Card } from '../../ui/Card';
import { Section } from '../../ui/Section';
import styles from './fixtures.module.css';

const readOnly: TreePermissions = {
  createWorkspace: false,
  createAgent: false,
  pauseSandbox: false,
  deleteSandbox: false,
  removeWorkspace: false,
  stopAgent: false,
  deleteAgent: false,
  exportHistory: false,
};
const workspace = workspaceFixture();
const sandbox = { ...sandboxFixture(), nyxidServices: ['github'] };
const emptySandbox = {
  ...sandbox,
  workspaces: [],
  workspaceCount: 0,
  worktreeCount: 0,
  agentCount: 0,
};
const contents = { agents: [AGENT_DETAIL], workspaces: [workspace], failed: false };
const unavailable = { agents: [], workspaces: [], failed: true };
const empty = { agents: [], workspaces: [], failed: false };
const noop = () => undefined;
const passiveActions = {
  onRetry: noop,
  onWorkspaceCreated: noop,
  onAction: noop,
  onNavigate: noop,
};
const profiles = referenceClient();
const baseClient = agentClient({
  readAgentResources: async () => ({
    agent_id: AGENT_DETAIL.id,
    sandbox_id: sandbox.id,
    uptime_ms: 168_000,
    memory_bytes_used: 1024 ** 3,
    memory_bytes_limit: 8 * 1024 ** 3,
    cpu_millis_limit: 4000,
    cpu_usage_usec: null,
    memory_bytes_peak: null,
    stall_permille: null,
    ceiling_hits: null,
    allocation_failures: null,
    kills: null,
    received_bytes: null,
    sent_bytes: null,
  }),
});
const installed = {
  id: 'typescript',
  name: 'TypeScript',
  source: 'ornn',
  version: '1.2',
  status: 'installed',
} as const;

function skillClient(result: AgentSkillsView) {
  return agentClient({
    readAgentSkills: async () => result,
    installAgentSkill: async () => ({
      ...result,
      items: [{ ...installed, status: 'pending' }],
      pending: true,
    }),
  });
}

const readySkills = skillClient({ items: [installed], can_install: true, pending: false });
const emptySkills = skillClient({ items: [], can_install: true, pending: false });
const installingSkills = skillClient({
  items: [{ ...installed, status: 'pending' }],
  can_install: false,
  pending: true,
});
const failedSkills = agentClient({
  readAgentSkills: async () => {
    throw new Error('Fixture skill read failed');
  },
});

type State = 'Loading' | 'Ready' | 'Empty' | 'Unavailable';
type MachineState = State | 'Paused' | 'Retired';
type ToolsState = State | 'Installing';

function StateButtons<State extends string>({
  states,
  selected,
  onSelect,
}: {
  readonly states: readonly State[];
  readonly selected: State;
  readonly onSelect: (state: State) => void;
}) {
  return (
    <div className={styles.scenarios} role="group" aria-label="Fixture states">
      {states.map((state) => (
        <Button key={state} aria-pressed={selected === state} onClick={() => onSelect(state)}>
          {state}
        </Button>
      ))}
    </div>
  );
}

function contentsFor(state: State) {
  if (state === 'Loading') return undefined;
  if (state === 'Empty') return empty;
  if (state === 'Unavailable') return unavailable;
  return contents;
}

export function OverviewScenario() {
  const [state, setState] = useState<State>('Ready');
  return (
    <PageShell title={sandbox.name}>
      <StateButtons
        states={['Loading', 'Ready', 'Empty', 'Unavailable']}
        selected={state}
        onSelect={setState}
      />
      <CmaClientProvider client={baseClient} profiles={profiles}>
        <SandboxOverview
          {...passiveActions}
          sandbox={state === 'Empty' ? emptySandbox : sandbox}
          contents={contentsFor(state)}
          permissions={readOnly}
          onSelect={noop}
        />
      </CmaClientProvider>
    </PageShell>
  );
}

export function ToolsScenario() {
  const [state, setState] = useState<ToolsState>('Ready');
  const client =
    state === 'Empty'
      ? emptySkills
      : state === 'Installing'
        ? installingSkills
        : state === 'Unavailable'
          ? failedSkills
          : readySkills;
  const tools =
    state === 'Loading' || state === 'Unavailable'
      ? undefined
      : state === 'Empty'
        ? []
        : sandbox.nyxidServices;
  return (
    <PageShell title={sandbox.name}>
      <StateButtons
        states={['Loading', 'Ready', 'Empty', 'Installing', 'Unavailable']}
        selected={state}
        onSelect={setState}
      />
      <CmaClientProvider client={client} profiles={profiles}>
        <SandboxAccess
          sandbox={{ ...sandbox, nyxidServices: tools }}
          contents={state === 'Loading' ? undefined : empty}
          owner={state === 'Loading' ? 'fixture-owner' : undefined}
          active
          onRetry={noop}
        />
        {state !== 'Loading' && (
          <Section title="Skill catalogue">
            <Card>
              <SkillsSettings
                active
                busy={false}
                agentId={AGENT_DETAIL.id}
                catalogDrawerFor={AGENT_DETAIL.title ?? 'Task'}
                workspaceLabel={workspace.name}
              />
            </Card>
          </Section>
        )}
      </CmaClientProvider>
    </PageShell>
  );
}

export function MachineScenario() {
  const [state, setState] = useState<MachineState>('Paused');
  const detail =
    state === 'Paused'
      ? sandboxFixture('paused')
      : state === 'Retired'
        ? sandboxFixture('retired')
        : state === 'Empty'
          ? emptySandbox
          : sandbox;
  const current = state === 'Paused' || state === 'Retired' ? contents : contentsFor(state);
  return (
    <PageShell title={sandbox.name}>
      <StateButtons
        states={['Loading', 'Ready', 'Empty', 'Paused', 'Unavailable', 'Retired']}
        selected={state}
        onSelect={setState}
      />
      <CmaClientProvider client={baseClient}>
        <SandboxMachine
          visible
          settingsLoaded
          busy={false}
          sandbox={detail}
          contents={current}
          onRetry={noop}
          directories={
            <SandboxWorkspaces
              {...passiveActions}
              sandbox={detail}
              contents={current}
              permissions={readOnly}
            />
          }
        />
      </CmaClientProvider>
    </PageShell>
  );
}

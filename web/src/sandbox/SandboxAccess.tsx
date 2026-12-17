import pageStyles from './SandboxPage.module.css';
import sectionStyles from '../ui/Section.module.css';
import {
  useImperativeHandle,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
  type Ref,
} from 'react';
import type { AgentDetail, SandboxDetail } from '../api/types';
import { SkillsSettings, type ObserveSkillSummary } from '../agent/SkillsSettings';
import { agentDisplayTitle } from '../agent/presentation';
import { REQUIRED_AGENT_SCOPES } from '../agent/requiredScopes';
import { GitHubConnectionCard } from '../connections/GithubConnectionCard';
import type { ConnectionTarget } from '../connections/client';
import { useScopeSettings } from '../agent/ScopeSettings';
import { useResourceAuthority } from '../data/resourceQuery';
import { ConnectionWizard } from '../connections/ConnectionWizard';
import { AsyncStatus } from '../ui/AsyncStatus';
import { EmptyState } from '../ui/EmptyState';
import { Modal } from '../ui/Modal';
import { ScopePicker } from '../agent/ScopePicker';
import { IconCloseOutline16, IconPlusOutline16 } from '../ui/icons';
import { loadScopeUpdate } from '../agent/scopeUpdateStorage';
import { Button } from '../ui/Button';
import { Badge } from '../ui/Badge';
import { ServiceBrandIcon } from '../ui/icons/brands/ServiceBrandIcon';
import type { SandboxContents } from '../resources/retainedOwnerViews';
import { Card } from '../ui/Card';
import { ListRow } from '../ui/ListRow';
import { Section } from '../ui/Section';
import { SkeletonRows } from '../ui/Skeleton';
import { invalidateToasts, publishToast, setToastScope } from '../state/toasts';
import {
  connectedToolStates,
  environmentName,
  installedSkillsUnreported,
  missingWorkspaceDetails,
  optionalSandboxServices,
  optionalTool,
} from './environmentDisplay';
import { useToolCatalogue } from './useToolCatalogue';

const noTaskSkills = { title: 'No task skills to show' };
const workspaceHeading = `${sectionStyles.sectionTitle} ${pageStyles.workspaceHeading}`;

function ToolName({ name, href }: { readonly name: string; readonly href?: string }) {
  if (!href) return name;
  return (
    <a href={href} target="_blank" rel="noopener noreferrer">
      {name}
    </a>
  );
}

export function SandboxConnectedTools({
  tools,
  active,
}: {
  readonly tools: readonly string[];
  readonly active: boolean;
}) {
  const catalogue = useToolCatalogue(active && tools.length > 0);
  return (
    <span className={pageStyles['sandbox-page__references']}>
      {tools.map((id) => (
        <Badge key={id} tone="active" wrap>
          <ToolName {...catalogue(id)} />
        </Badge>
      ))}
    </span>
  );
}

function ConnectedToolsCard({
  tools,
  active,
  actions,
  loading,
  retry,
}: {
  readonly tools?: readonly string[];
  readonly active: boolean;
  readonly actions?: (id: string, name: string) => ReactNode;
  readonly loading?: boolean;
  readonly retry?: ReactNode;
}) {
  const catalogue = useToolCatalogue(active && Boolean(tools?.length));
  return (
    <Card layout={tools?.length ? 'body' : 'list'} placement={pageStyles.connectedToolCard}>
      {tools?.length ? (
        <ul className={pageStyles.providerGrid} aria-label="Connected tools">
          {tools.map((id) => {
            const { name, href } = catalogue(id);
            return (
              <li key={id}>
                <ListRow
                  leading={<ServiceBrandIcon serviceId={id} label={name} />}
                  title={actions ? name : <ToolName name={name} href={href} />}
                  description={<Badge tone="active">Access granted</Badge>}
                  trailing={actions?.(id, name)}
                />
              </li>
            );
          })}
        </ul>
      ) : loading ? (
        <SkeletonRows rows={1} label="Loading connected tools" />
      ) : (
        <EmptyState {...connectedToolStates[tools ? 'empty' : 'unreported']} action={retry} />
      )}
    </Card>
  );
}

export function SandboxToolAccess({
  detail,
  owner,
  active,
  sandboxRevision,
  observedServices,
  openToolPickerRef,
}: {
  readonly detail: AgentDetail;
  readonly observedServices?: readonly string[];
  readonly owner: string;
  readonly active: boolean;
  readonly sandboxRevision: number;
  readonly openToolPickerRef?: Ref<() => void>;
}) {
  const update = useScopeSettings({
    detail,
    owner,
    active,
    observedServices,
    observedRevision: sandboxRevision,
  });
  const [open, setOpen] = useState(Boolean(update.intent || update.error));
  const [connecting, setConnecting] = useState(false);
  const [showGitHub, setShowGitHub] = useState(false);
  const addButton = useRef<HTMLButtonElement>(null);
  const removeOpener = useRef<HTMLButtonElement>(null);
  const openPicker = () => {
    removeOpener.current = null;
    setOpen(true);
  };
  useImperativeHandle(openToolPickerRef, () => openPicker);
  const granted = update.granted.filter(optionalTool);
  const result = update.result;
  const { enabled, epoch, subject } = useResourceAuthority();
  const toastResource = `sandbox-tools:${detail.sandbox.id}`;
  const announced = useRef<string>(undefined);
  useLayoutEffect(() => {
    const scope = { viewerId: owner, authEpoch: epoch, resource: toastResource };
    return () => invalidateToasts(scope);
  }, [owner, epoch, toastResource, sandboxRevision, enabled, subject]);
  useLayoutEffect(() => {
    if (!enabled || (subject !== undefined && subject !== owner)) return;
    if (result?.status !== 'succeeded' || announced.current === result.id) return;
    announced.current = result.id;
    const scope = {
      viewerId: owner,
      authEpoch: epoch,
      resource: toastResource,
      stateRevision: String(sandboxRevision),
    };
    setToastScope(scope);
    publishToast({ id: toastResource, scope, tone: 'success', message: 'Tool access updated.' });
    setOpen(false);
  }, [enabled, epoch, owner, result, sandboxRevision, subject, toastResource]);
  const connection = update.connections;
  const needsConnection = connection.needsConnection;
  const connectionCheckError = connection.error && 'Tool connections could not be checked.';
  const githubTarget: ConnectionTarget = {
    type: 'agent_service_access',
    id: detail.id,
    services: [...new Set([...REQUIRED_AGENT_SCOPES, ...granted])],
  };
  const close = () => {
    update.discard();
    setConnecting(false);
    setOpen(false);
  };
  return (
    <Section
      title="Connected tools"
      description="Shared by all tasks in this environment"
      actions={
        <Button
          ref={addButton}
          size="responsive"
          variant="outline"
          icon={<IconPlusOutline16 />}
          onClick={openPicker}
        >
          Add tool
        </Button>
      }
    >
      <ConnectedToolsCard
        tools={granted}
        active={active}
        actions={(id, name) => (
          <>
            {id === 'api-github' ? (
              <Button
                size="responsive"
                variant="ghost"
                aria-expanded={showGitHub}
                aria-label={showGitHub ? 'Hide GitHub connections' : 'View GitHub connections'}
                onClick={() => setShowGitHub(!showGitHub)}
              >
                Manage
              </Button>
            ) : null}
            <Button
              size="responsive"
              variant="ghost"
              icon={<IconCloseOutline16 />}
              aria-label={`Remove ${name}`}
              disabled={update.locked}
              onClick={(event) => {
                removeOpener.current = event.currentTarget;
                update.remove(id);
                setOpen(true);
              }}
            />
          </>
        )}
      />
      {active && showGitHub && granted.includes('api-github') ? (
        <GitHubConnectionCard owner={owner} target={githubTarget} currentId={null} />
      ) : null}
      <Modal
        open={active && open}
        title="Add tools"
        onClose={close}
        recoverFocusOnContentChange
        getReturnFocus={() => {
          const opener = removeOpener.current;
          return opener?.isConnected && !opener.disabled ? opener : addButton.current;
        }}
        footer={
          <>
            <Button size="responsive" variant="outline" onClick={close}>
              Cancel
            </Button>
            <Button
              size="responsive"
              variant="primary"
              disabled={!update.canSave}
              data-visible-pending={update.pending || undefined}
              onClick={() => void update.save()}
            >
              {update.pending
                ? 'Saving tools…'
                : update.intent && !update.intent.requestId
                  ? 'Retry tool update'
                  : 'Save tools'}
            </Button>
          </>
        }
      >
        <ScopePicker
          optionalOnly
          value={update.selected}
          granted={update.granted}
          onChange={update.choose}
          disabled={update.locked}
        />
        <div className={pageStyles.toolFeedback}>
          {detail.sandbox.status === 'paused' ? (
            <p>The Sandbox is paused. Saved access will be applied when you resume it.</p>
          ) : null}
          {connection.checking ? (
            <AsyncStatus as="p" live="polite">
              Checking tool connections…
            </AsyncStatus>
          ) : null}
          {connectionCheckError || needsConnection ? (
            <ListRow
              title={connectionCheckError || <Badge tone="warning">Connection needed</Badge>}
              description={needsConnection && 'Connect the selected tools before saving.'}
              trailing={
                <>
                  {needsConnection && (
                    <Button size="sm" onClick={() => setConnecting(true)}>
                      Connect services before saving
                    </Button>
                  )}
                  <Button size="sm" onClick={connection.retry}>
                    {needsConnection ? 'Check connections again' : 'Retry connection check'}
                  </Button>
                </>
              }
            />
          ) : null}
          {update.intent?.requestId && result?.connection ? (
            <Button size="sm" onClick={() => setConnecting(true)}>
              Review service connections
            </Button>
          ) : null}
          {update.error ? <p role="alert">{update.error}</p> : null}
          {update.needsReload ? (
            <ListRow
              title={
                <span role="alert">
                  Access could not be updated. Reload current access before trying again.
                </span>
              }
              trailing={
                <Button size="sm" disabled={update.pending} onClick={update.reload}>
                  Reload current access
                </Button>
              }
            />
          ) : null}
          {update.intent?.requestId && !update.needsReload ? (
            <AsyncStatus as="p" live="polite">
              Updating tool access…
            </AsyncStatus>
          ) : null}
        </div>
      </Modal>
      {connecting && open && active ? (
        <ConnectionWizard
          target={result?.connection?.target ?? connection.target}
          expectedOwner={owner}
          presentation="dialog"
          description="Connect the selected tools, then return here to save tool access."
          onCancel={() => setConnecting(false)}
          onReady={(report) => {
            connection.connected(report);
            setConnecting(false);
          }}
        />
      ) : null}
    </Section>
  );
}

const RUNNING = ['starting', 'ready', 'working', 'waiting_approval', 'paused'];

/**
 * The Agent whose service-access command carries a scope change.
 *
 * The key belongs to the Sandbox, but the public command is addressed to one
 * of its Agents, which is notified when the key changes. An Agent holding a
 * retained unsent or unconfirmed update comes first, so a retry keeps its
 * original key and request; then a running Agent; then any Agent.
 */
function scopeAgent(agents: readonly AgentDetail[], owner: string): AgentDetail | undefined {
  const live = agents.filter((agent) => agent.status !== 'deleted');
  return (
    live.find((agent) => {
      const saved = loadScopeUpdate(owner, agent.id);
      return saved.intent !== undefined || saved.error !== undefined;
    }) ??
    live.find((agent) => RUNNING.includes(agent.status)) ??
    live[0]
  );
}

export function SandboxAccess({
  sandbox,
  contents,
  owner,
  active,
  readSkills = active,
  onSkillSummary,
  openToolPickerRef,
  busy,
  onRetry,
}: {
  readonly sandbox: SandboxDetail;
  readonly contents?: SandboxContents;
  /** The signed-in viewer, when they own this Sandbox. */
  readonly owner?: string;
  /** Whether the tab is on screen; the editor checks connections only then. */
  readonly active: boolean;
  readonly readSkills?: boolean;
  readonly onSkillSummary?: ObserveSkillSummary;
  readonly openToolPickerRef?: Ref<() => void>;
  readonly busy?: boolean;
  readonly onRetry: () => void;
}) {
  // Keep the first choice while it remains, so a refresh of the children
  // cannot swap the editor away from a selection that has not been saved.
  const [chosen, setChosen] = useState<string>();
  const kept = contents?.agents.find((agent) => agent.id === chosen && agent.status !== 'deleted');
  const agent = owner && contents ? (kept ?? scopeAgent(contents.agents, owner)) : undefined;
  if (agent && agent.id !== chosen) setChosen(agent.id);
  const hasAgents = contents?.workspaces.some((workspace) =>
    workspace.agents.some((row) => row.status !== 'deleted'),
  );
  const skillsUnavailable = !owner || contents?.failed;
  const optional = optionalSandboxServices(sandbox, contents);
  const awaitingWorkspace = missingWorkspaceDetails(sandbox, contents?.workspaces).length > 0;
  const awaitingAgent =
    !skillsUnavailable && (contents === undefined || hasAgents || awaitingWorkspace);
  const retry = owner && contents?.failed && (
    <Button variant="outline" size="sm" onClick={onRetry}>
      Try again
    </Button>
  );
  const singleSkillTarget = !contents?.failed && contents?.agents.length === 1;
  const skillsHeading = useId();
  const workspaceSkills = owner && agent && (
    <div
      className={pageStyles.detailStack}
      role={singleSkillTarget ? undefined : 'region'}
      aria-labelledby={singleSkillTarget ? undefined : skillsHeading}
    >
      {!singleSkillTarget && (
        <h2 id={skillsHeading} className={workspaceHeading}>
          Skills by workspace
        </h2>
      )}
      {contents?.failed ? <p>Some workspaces or tasks could not be loaded.</p> : null}
      {contents?.workspaces.map((workspace) => {
        const tasks = contents.agents.filter(
          (agent) => agent.workspace.id === workspace.id && agent.status !== 'deleted',
        );
        if (!tasks.length) return null;
        const workspaceLabel = environmentName(workspace.name, workspace.id, 'Workspace');
        return (
          <div key={workspace.id} className={pageStyles.detailStack}>
            {tasks.length > 1 && <h3 className={workspaceHeading}>{workspaceLabel}</h3>}
            {tasks.map((agent) => (
              <SkillsSettings
                key={agent.id}
                agentId={agent.id}
                viewerId={owner}
                active={active}
                readActive={readSkills}
                onSkillSummary={onSkillSummary}
                busy={!!busy || agent.status !== 'ready'}
                catalogDrawerFor={environmentName(agentDisplayTitle(agent), agent.id, 'Task')}
                workspaceLabel={tasks.length === 1 ? workspaceLabel : undefined}
                workspaceSection={singleSkillTarget}
              />
            ))}
          </div>
        );
      })}
    </div>
  );
  return (
    <div className={pageStyles.detailStack}>
      {owner && agent ? (
        <SandboxToolAccess
          key={JSON.stringify([owner, agent.id])}
          detail={agent}
          owner={owner}
          active={active}
          sandboxRevision={sandbox.revision}
          observedServices={sandbox.nyxidServices}
          openToolPickerRef={openToolPickerRef}
        />
      ) : (
        <Section title="Connected tools">
          <ConnectedToolsCard
            tools={optional}
            active={active}
            loading={optional === undefined && awaitingAgent}
            retry={optional === undefined ? retry : undefined}
          />
          {retry ? (
            optional && <ListRow title="Service access could not be loaded." trailing={retry} />
          ) : owner && !awaitingAgent && !hasAgents ? (
            <p>Tool access can be changed once this environment has a task.</p>
          ) : null}
        </Section>
      )}
      {workspaceSkills || (
        <Section title="Skills by workspace">
          <Card placement={pageStyles.taskPreview}>
            {awaitingAgent ? (
              <SkeletonRows rows={2} label="Loading skills" />
            ) : (
              <EmptyState {...(skillsUnavailable ? installedSkillsUnreported : noTaskSkills)} />
            )}
          </Card>
        </Section>
      )}
    </div>
  );
}

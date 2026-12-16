import { useMemo, useState } from 'react';
import type { AgentDetail, SandboxDetail, SandboxProfileSettings } from '../api/types';
import { SkillsSettings } from '../agent/SkillsSettings';
import { agentDisplayTitle } from '../agent/presentation';
import { REQUIRED_AGENT_SCOPES } from '../agent/requiredScopes';
import { GitHubConnectionCard } from '../connections/GithubConnectionCard';
import type { ConnectionTarget } from '../connections/client';
import { ScopeSettings } from '../agent/ScopeSettings';
import { loadScopeUpdate } from '../agent/scopeUpdateStorage';
import { Alert } from '../ui/Alert';
import styles from './SandboxBand.module.css';
import { Button } from '../ui/Button';
import { IconChevronDownOutline14, IconChevronRightOutline14 } from '../ui/icons';
import { ReferenceLink } from '../profiles/ReferenceLink';
import { isCodexConnection } from '../profiles/modelProvider';
import type { SandboxContents } from '../resources/retainedOwnerViews';

/**
 * The services every Agent in this Sandbox may call through its shared NyxID
 * key, as the public Sandbox record reports them.
 *
 * Effective reach comes from the Sandbox's service list, with an Agent's
 * lineage as the older-server fallback. Requested profile scope is shown
 * separately and never stands in for reach: unconfirmed access says so.
 */
export function SandboxServiceReach({
  sandbox,
  contents,
  settings,
}: {
  readonly sandbox: SandboxDetail;
  readonly contents?: SandboxContents;
  readonly settings?: SandboxProfileSettings;
}) {
  const reach = (sandbox.nyxidServices ?? contents?.agents[0]?.reach)?.filter(
    (id) => !isCodexConnection(id),
  );
  return (
    <dl>
      <div>
        <dt>NyxID services</dt>
        <dd>
          {reach === undefined ? (
            'Access not yet confirmed'
          ) : reach.length === 0 ? (
            'None'
          ) : (
            <ul className="sandbox-page__references">
              {reach.map((id) => (
                <li key={id}>
                  <ReferenceLink kind="service" id={id} />
                </li>
              ))}
            </ul>
          )}
          {reach === undefined && settings !== undefined && settings.nyxidServices.length > 0 ? (
            <>
              <p>Requested services</p>
              <ul className="sandbox-page__references">
                {settings.nyxidServices
                  .filter((id) => !isCodexConnection(id))
                  .map((id) => (
                    <li key={id}>
                      <ReferenceLink kind="service" id={id} />
                    </li>
                  ))}
              </ul>
            </>
          ) : null}
        </dd>
      </div>
    </dl>
  );
}

export function optionalSandboxServices(sandbox: SandboxDetail, contents?: SandboxContents) {
  return (sandbox.nyxidServices ?? contents?.agents[0]?.reach)?.filter(
    (id) => !isCodexConnection(id) && !REQUIRED_AGENT_SCOPES.some((required) => required === id),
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

/** The Access tab — the shared style contracts*/
export function SandboxAccess({
  sandbox,
  contents,
  owner,
  active,
  busy,
  onRetry,
}: {
  readonly sandbox: SandboxDetail;
  readonly contents?: SandboxContents;
  /** The signed-in viewer, when they own this Sandbox. */
  readonly owner?: string;
  /** Whether the tab is on screen; the editor checks connections only then. */
  readonly active: boolean;
  readonly busy?: boolean;
  readonly onRetry: () => void;
}) {
  const candidate =
    owner === undefined || contents === undefined ? undefined : scopeAgent(contents.agents, owner);
  // Keep the first choice while it remains, so a refresh of the children
  // cannot swap the editor away from a selection that has not been saved.
  const [chosen, setChosen] = useState<string>();
  const kept = contents?.agents.find((agent) => agent.id === chosen && agent.status !== 'deleted');
  if (kept === undefined && candidate !== undefined && chosen !== candidate.id)
    setChosen(candidate.id);
  const agent = kept ?? candidate;
  const hasAgents = contents?.workspaces.some((workspace) =>
    workspace.agents.some((row) => row.status !== 'deleted'),
  );
  const optional = optionalSandboxServices(sandbox, contents);
  const [showGitHub, setShowGitHub] = useState(false);
  const githubTarget = useMemo<ConnectionTarget | undefined>(
    () =>
      agent === undefined
        ? undefined
        : {
            type: 'agent_service_access',
            id: agent.id,
            services: [
              ...new Set([
                ...REQUIRED_AGENT_SCOPES,
                ...agent.reach.filter((id) => !isCodexConnection(id)),
              ]),
            ],
          },
    [agent],
  );
  const canInspectGitHub = owner && githubTarget && optional?.includes('api-github');
  return (
    <>
      <section className="sandbox-page__band" aria-label="Authorized tools">
        <h2>Authorized tools</h2>
        {optional === undefined ? (
          <p>Access not yet confirmed</p>
        ) : optional.length ? (
          <ul className="sandbox-page__references">
            {optional.map((id) => (
              <li key={id}>
                <ReferenceLink kind="service" id={id} />
              </li>
            ))}
          </ul>
        ) : (
          <p>No optional tools</p>
        )}
        {owner && agent ? (
          <details className="sandbox-runtime-details" data-scope-editor="">
            <summary>Add or remove tools</summary>
            <ScopeSettings
              key={`scope:${owner}:${agent.id}`}
              detail={agent}
              owner={owner}
              active={active}
            />
          </details>
        ) : owner && contents?.failed ? (
          <Alert
            placement={styles.alertPlacement}
            tone="warning"
            live={false}
            actions={
              <Button variant="outline" size="sm" onClick={onRetry}>
                Try again
              </Button>
            }
          >
            Service access could not be loaded.
          </Alert>
        ) : owner && contents && !hasAgents ? (
          <p>Tool access can be changed once this environment has a task.</p>
        ) : null}
        {canInspectGitHub ? (
          <div className="sandbox-page__disclosure-row">
            <Button
              variant="outline"
              size="sm"
              icon={showGitHub ? <IconChevronDownOutline14 /> : <IconChevronRightOutline14 />}
              aria-expanded={showGitHub}
              onClick={() => setShowGitHub((open) => !open)}
            >
              {showGitHub ? 'Hide GitHub connections' : 'View GitHub connections'}
            </Button>
            {showGitHub && active ? (
              <GitHubConnectionCard owner={owner} target={githubTarget} currentId={null} />
            ) : null}
          </div>
        ) : null}
      </section>
      <section className="sandbox-page__band" aria-label="Skills by workspace">
        <h2>Skills by Workspace</h2>
        {owner && contents === undefined ? <p>Loading workspaces…</p> : null}
        {owner && contents?.failed ? <p>Some workspaces or tasks could not be loaded.</p> : null}
        {!owner || (contents && !hasAgents && !contents.failed) ? (
          <p>Skills are available for tasks in this environment.</p>
        ) : null}
        {owner
          ? contents?.workspaces.map((workspace) => {
              const tasks = contents.agents.filter(
                (agent) => agent.workspace.id === workspace.id && agent.status !== 'deleted',
              );
              if (tasks.length === 0) return null;
              return (
                <section key={workspace.id} className="sandbox-page__workspace">
                  <h3>{workspace.name}</h3>
                  {tasks.map((agent) => {
                    const title = agentDisplayTitle(agent);
                    return (
                      <section key={agent.id} aria-label={`Skills for ${title}`}>
                        <h4>{title}</h4>
                        <SkillsSettings
                          agentId={agent.id}
                          viewerId={owner}
                          active={active}
                          busy={!!busy || agent.status !== 'ready'}
                          catalogDrawerFor={title}
                        />
                      </section>
                    );
                  })}
                </section>
              );
            })
          : null}
      </section>
    </>
  );
}

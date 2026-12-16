import pageStyles from './SandboxPage.module.css';
import { useState } from 'react';
import type { SandboxDetail } from '../api/types';
import { agentDisplayTitle } from '../agent/presentation';
import type { SkillSummary } from '../agent/SkillsSettings';
import type { AppRoute } from '../routing/routes';
import { ResourceLink } from '../resources/ResourceLink';
import type { SandboxContents } from '../resources/retainedOwnerViews';
import { Button } from '../ui/Button';
import { Badge } from '../ui/Badge';
import { Card } from '../ui/Card';
import { EmptyState } from '../ui/EmptyState';
import { ListRow } from '../ui/ListRow';
import { Section } from '../ui/Section';
import {
  IconAgentPresetOutline16,
  IconChevronDownOutline14,
  IconChevronRightOutline14,
  IconPlusOutline16,
} from '../ui/icons';
import type { TreeAction, TreePermissions } from '../shell/Tree';
import { Skeleton } from '../ui/Skeleton';
import { AsyncStatus } from '../ui/AsyncStatus';
import { sandboxChildrenReadable } from './lifecycle';
import { SandboxChildBadge } from './SandboxChildBadge';
import { SandboxConnectedTools } from './SandboxAccess';
import type { SandboxTab } from './sandboxTabRoute';
import {
  connectedToolStates,
  environmentDate,
  environmentName,
  environmentSandboxRelease,
  environmentWorkspacePath,
  installedSkillsUnreported,
  missingWorkspaceDetails,
  optionalSandboxServices,
} from './environmentDisplay';

const taskPreviewLimit = 5;

function CapabilityPlaceholder({ label }: { readonly label: string }) {
  return (
    <AsyncStatus as="span" live="polite" aria-label={label}>
      <Skeleton width={108} />
    </AsyncStatus>
  );
}

function summarizeSkills(summaries: readonly (SkillSummary | undefined)[] | undefined) {
  if (!summaries || summaries.includes('unavailable'))
    return {
      state: 'unreported',
      description: installedSkillsUnreported.description,
    } as const;
  if (summaries.includes(undefined))
    return {
      state: 'pending',
      description: <CapabilityPlaceholder label="Loading skills" />,
    } as const;
  const observed = summaries.filter((summary) => typeof summary === 'object');
  const installed = new Map<string, string>();
  for (const { items } of observed) {
    for (const { id, name, status } of items) {
      if (status === 'installed' && !installed.has(id))
        installed.set(id, environmentName(name, id, 'Skill'));
    }
  }
  if (!installed.size) {
    if (observed.some(({ pending, items }) => pending || items.length > 0))
      return {
        state: 'reported',
        description: observed.some(({ pending }) => pending)
          ? 'Installing skills…'
          : 'No custom skills installed',
      } as const;
    return {
      state: 'empty',
      description: 'Add a skill to make it available in this workspace.',
    } as const;
  }
  return {
    state: 'reported',
    description: (
      <span className={pageStyles.skillSummary}>
        {Array.from(installed)
          .slice(0, 3)
          .map(([id, name]) => (
            <Badge key={id} tone="neutral">
              {name}
            </Badge>
          ))}
        {installed.size > 3 ? `+${installed.size - 3} more` : null}
      </span>
    ),
  } as const;
}

export function SandboxOverview({
  sandbox,
  contents,
  active = true,
  skillSummaries,
  permissions,
  createReason,
  onAction,
  onRetry,
  onSelect,
  onAddTools,
  showAddTool,
  onNavigate,
}: {
  readonly sandbox: SandboxDetail;
  readonly contents?: SandboxContents;
  readonly active?: boolean;
  readonly skillSummaries?: readonly (SkillSummary | undefined)[];
  readonly permissions: TreePermissions;
  readonly createReason?: string;
  readonly onAction: (action: TreeAction) => void;
  readonly onRetry: () => void;
  readonly onSelect: (tab: SandboxTab) => void;
  readonly onAddTools?: () => void;
  readonly showAddTool?: boolean;
  readonly onNavigate: (route: AppRoute) => void;
}) {
  const [showAll, setShowAll] = useState(false);
  const workspaces = sandbox.workspaces.filter(({ status }) => status !== 'removed');
  const details = contents?.workspaces;
  const awaitingWorkspaces =
    !contents?.failed && missingWorkspaceDetails(sandbox, details).length > 0;
  const reportedTasks = details?.flatMap((workspace) =>
    workspace.agents
      .filter((agent) => agent.status !== 'deleted')
      .map((agent) => ({ agent, workspace })),
  );
  const tasks = awaitingWorkspaces && reportedTasks?.length === 0 ? undefined : reportedTasks;
  const tools = optionalSandboxServices(sandbox, contents);
  const awaitingTools =
    tools === undefined &&
    showAddTool &&
    !onAddTools &&
    !contents?.failed &&
    (contents === undefined || awaitingWorkspaces || Boolean(reportedTasks?.length));
  const toolsState = awaitingTools
    ? 'pending'
    : tools === undefined
      ? 'unreported'
      : tools.length === 0
        ? 'empty'
        : 'reported';
  const skills = summarizeSkills(skillSummaries);
  const showCombined =
    skills.state === toolsState && (toolsState === 'empty' || toolsState === 'unreported');
  const mixedEmpty =
    (skills.state === 'empty' && toolsState === 'unreported') ||
    (toolsState === 'empty' && skills.state === 'unreported');
  const openTools = (
    <Button size="responsive" variant="ghost" onClick={() => onSelect('tools')}>
      Open Tools & Skills
    </Button>
  );
  const capabilityRows = showCombined
    ? [
        {
          id: 'summary',
          title:
            toolsState === 'empty' ? 'No tools or skills yet' : 'Tools and skills not reported',
          description:
            toolsState === 'empty'
              ? 'Add a tool or install a skill in Tools & Skills.'
              : 'Current connections and installed skills are unavailable.',
          trailing: toolsState === 'empty' && openTools,
        },
      ]
    : [
        {
          id: 'tools',
          ...(tools?.length || awaitingTools
            ? {
                title: 'Connected tools',
                description: tools ? (
                  <SandboxConnectedTools tools={tools} active={active} />
                ) : (
                  <CapabilityPlaceholder label="Loading connected tools" />
                ),
              }
            : connectedToolStates[tools ? 'empty' : 'unreported']),
          trailing: mixedEmpty
            ? toolsState === 'empty' && openTools
            : showAddTool &&
              toolsState !== 'unreported' && (
                <Button
                  size="responsive"
                  variant="outline"
                  icon={<IconPlusOutline16 />}
                  onClick={onAddTools}
                  disabled={!onAddTools}
                >
                  Add tool
                </Button>
              ),
        },
        {
          id: 'skills',
          title: {
            empty: 'No skills installed',
            unreported: installedSkillsUnreported.title,
            pending: 'Skills',
            reported: 'Skills',
          }[skills.state],
          description: skills.description,
          trailing: mixedEmpty ? (
            skills.state === 'empty' && openTools
          ) : (
            <Button size="responsive" variant="outline" onClick={() => onSelect('tools')}>
              View skills by workspace
            </Button>
          ),
        },
      ];
  const workspace = workspaces[0];
  const workspacePath = environmentWorkspacePath(
    contents?.workspaces.find(({ id }) => id === workspace?.id)?.path,
  );
  const workspaceName = environmentName(
    workspace?.name,
    workspace?.id ?? '',
    'Workspace unavailable',
  );
  const pendingTasks = Math.min(
    taskPreviewLimit,
    Math.max(
      1,
      workspaces.reduce((total, workspace) => total + workspace.agentCount, 0),
    ),
  );
  const taskListNotice =
    tasks?.length === 0
      ? contents?.failed
        ? { title: 'Tasks not reported', description: 'A current task list is unavailable.' }
        : {
            title: 'No tasks yet',
            description: 'Tasks started in this environment will appear here.',
          }
      : contents?.failed
        ? { title: 'Some tasks could not be loaded.' }
        : undefined;
  return (
    <div className={pageStyles.overview}>
      <Section
        title="Tasks"
        description={
          tasks === undefined || contents?.failed || awaitingWorkspaces
            ? undefined
            : `${tasks.length} in this environment`
        }
        actions={
          permissions.createAgent ? (
            <Button
              size="responsive"
              variant="outline"
              icon={<IconPlusOutline16 />}
              disabled={createReason !== undefined}
              title={createReason}
              onClick={() =>
                onAction({ kind: 'new_agent', sandboxId: sandbox.id, sandboxLabel: sandbox.name })
              }
            >
              New task
            </Button>
          ) : null
        }
      >
        <Card layout="list" placement={pageStyles.taskRows}>
          {!sandboxChildrenReadable(sandbox) ? (
            <p>Tasks appear when the environment is ready.</p>
          ) : tasks === undefined ? (
            <AsyncStatus aria-label="Loading tasks" live="polite">
              {Array.from({ length: pendingTasks }, (_, index) => (
                <ListRow
                  key={index}
                  leading={<Skeleton width={20} height={20} />}
                  title={<Skeleton width={108} />}
                  description={<Skeleton width={140} height={10} />}
                  trailing={<Skeleton width={14} height={14} />}
                />
              ))}
            </AsyncStatus>
          ) : (
            <>
              {taskListNotice && (
                <ListRow
                  {...taskListNotice}
                  trailing={
                    contents?.failed && (
                      <Button variant="outline" size="sm" onClick={onRetry}>
                        Try again
                      </Button>
                    )
                  }
                />
              )}
              {(showAll ? tasks : tasks.slice(0, taskPreviewLimit)).map(({ agent, workspace }) => {
                const title = environmentName(agentDisplayTitle(agent), agent.id, 'Task');
                const updated = environmentDate(agent.updatedAt);
                return (
                  <ListRow
                    key={agent.id}
                    leading={<IconAgentPresetOutline16 size={20} />}
                    title={
                      <ResourceLink
                        route={{ kind: 'agent', agentId: agent.id }}
                        onNavigate={onNavigate}
                      >
                        {title}
                      </ResourceLink>
                    }
                    description={
                      <span className={pageStyles.taskMetadata}>
                        <SandboxChildBadge sandbox={sandbox} status={agent.status} agent={agent} />
                        {updated === undefined ? null : (
                          <time dateTime={agent.updatedAt}> · {updated}</time>
                        )}
                        {workspaces.length > 1
                          ? ` · ${environmentName(workspace.name, workspace.id, 'Workspace')}`
                          : null}
                      </span>
                    }
                    trailing={
                      <span aria-hidden="true">
                        <IconChevronRightOutline14 />
                      </span>
                    }
                  />
                );
              })}
              {tasks.length > taskPreviewLimit ? (
                <Button
                  variant="outline"
                  size="sm"
                  icon={showAll ? <IconChevronDownOutline14 /> : <IconChevronRightOutline14 />}
                  aria-expanded={showAll}
                  onClick={() => setShowAll((current) => !current)}
                >
                  {showAll ? 'Show fewer tasks' : 'View all tasks'}
                </Button>
              ) : null}
            </>
          )}
        </Card>
      </Section>
      <Section title="Tools & Skills">
        <Card
          layout="list"
          placement={showCombined || mixedEmpty ? undefined : pageStyles.capabilityRows}
        >
          {capabilityRows.map(({ id, title, description, trailing }) =>
            showCombined || mixedEmpty ? (
              <EmptyState key={id} title={title} description={description} action={trailing} />
            ) : (
              <ListRow key={id} title={title} description={description} trailing={trailing} />
            ),
          )}
        </Card>
      </Section>
      <Card layout="list" placement={pageStyles.machineSummary}>
        <ListRow
          title={
            <span className={pageStyles.machineSummaryMeta}>
              Software version {environmentSandboxRelease(sandbox)} ·{' '}
              {workspacePath ? <code>{workspacePath}</code> : workspaceName}
            </span>
          }
          trailing={
            <Button size="responsive" variant="ghost" onClick={() => onSelect('machine')}>
              Machine details
            </Button>
          }
        />
      </Card>
    </div>
  );
}

import { useState, type FocusEvent, type ReactNode } from 'react';
import type { NavigationState } from '../shell/navigation';
import type { AgentLifecycleOperationView } from '../api/client';
import type { RuntimeAttention } from '../shell/runtimeAttention';
import type { AppRoute } from '../routing/routes';
import type { TaskTemplate } from './taskTemplateModel';
import type { AssistantReplyPreview } from '../api/replyPreview';
import { AgentMascot } from '../brand/AgentMascot';
import { DocsLink } from '../services/DocsLink';
import { TaskCrew } from './TaskCrew';
import { selectTaskHomePresentation } from './taskHomePresentation';
import { HomeRuntimeAttention } from './HomeRuntimeAttention';

function revealTaskComposer({ target }: FocusEvent<HTMLElement>) {
  if (target instanceof HTMLTextAreaElement)
    target.closest('.task-home__composer')?.scrollIntoView?.({ block: 'nearest' });
}

export interface TaskHomeOverview {
  readonly navigation?: NavigationState;
  readonly scope?: string;
  readonly onRetry?: () => void;
  readonly onNavigate?: (route: AppRoute) => void;
  readonly onSetupHandoff?: (operation: AgentLifecycleOperationView) => void;
  readonly onEnvironments?: () => void;
  readonly onReviewRuntime?: () => void;
  readonly attention?: RuntimeAttention;
  readonly authEpoch?: number;
  readonly visible?: boolean;
}

export function TaskHomeLayout({
  titleId,
  home,
  contextual,
  contextLabel,
  template,
  submitted,
  onNavigate,
  previews,
  capabilityFallback,
  children,
}: {
  readonly titleId: string;
  readonly home?: TaskHomeOverview;
  readonly contextual: boolean;
  readonly contextLabel?: string;
  readonly template?: TaskTemplate;
  readonly submitted: boolean;
  readonly onNavigate: (route: AppRoute) => void;
  readonly previews?: Readonly<Record<string, AssistantReplyPreview>>;
  readonly capabilityFallback?: ReactNode;
  readonly children: ReactNode;
}) {
  const [hour] = useState(() => new Date().getHours());
  const navigation = home?.scope ? undefined : home?.navigation;
  const overview = !contextual && !template && !submitted;
  const personalOverview = !home?.scope && overview;
  const { empty, crew } = selectTaskHomePresentation({ navigation, contextual });
  const first = overview && empty;
  const templateHeadlines = {
    research: 'What should it research?',
    spreadsheet: 'What should it analyze?',
    document: 'What should it write?',
    website: 'What should it build?',
    code: 'What should it code?',
  };
  const headline = submitted
    ? 'Task request'
    : template
      ? templateHeadlines[template.id]
      : first
        ? 'Give it a job.'
        : crew.length
          ? `Good ${hour < 12 ? 'morning' : hour < 18 ? 'afternoon' : 'evening'}.`
          : 'What should your Agent work on?';
  return (
    <section
      className="task-home"
      data-task-home
      data-contextual={contextual || undefined}
      data-first-visit={first || undefined}
      data-overview={personalOverview || undefined}
      aria-labelledby={titleId}
      onFocus={first ? revealTaskComposer : undefined}
    >
      {submitted ? null : contextual ? (
        <h2 className="sr-only" id={titleId}>
          New task in {contextLabel}
        </h2>
      ) : (
        <header className="task-home__heading">
          {first ? (
            <div className="task-home__first-mascot" aria-hidden="true">
              <span>Ready when you are</span>
              <AgentMascot visual={{ action: 'rest', label: '' }} size={96} decorative />
            </div>
          ) : null}
          <h1 id={titleId}>{headline}</h1>
          {template || first || (personalOverview && crew.length > 0) ? (
            <p className="task-home__intro">
              {template
                ? 'Fill in a few details. Your free-text draft is kept separately.'
                : 'What should your Agent work on? It gets its own cloud computer.'}
            </p>
          ) : null}
          {personalOverview ? null : <DocsLink view="start-a-task">Help starting a task</DocsLink>}
        </header>
      )}
      {personalOverview ? (
        <HomeRuntimeAttention attention={home?.attention} onReview={home?.onReviewRuntime} />
      ) : overview ? (
        <p className="task-home__context">
          Use the sidebar to browse Agents in the selected scope. New tasks use your personal
          environment.
        </p>
      ) : null}
      <div className="task-home__content">{children}</div>
      {personalOverview && !first ? (
        <TaskCrew
          navigation={navigation}
          onRetry={home?.onRetry}
          onNavigate={onNavigate}
          previews={previews}
        />
      ) : null}
      {personalOverview ? <DocsLink view="start-a-task">Help starting a task</DocsLink> : null}
      {personalOverview && navigation?.status === 'loading' ? null : capabilityFallback}
    </section>
  );
}

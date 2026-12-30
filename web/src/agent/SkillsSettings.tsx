import styles from './SkillsSettings.module.css';
import { useSessionMutation } from '../data/command';
import { recoverFocus } from '../ui/plate';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Alert } from '../ui/Alert';
import { useInstalledSkills } from '../data/agentDetails/installedSkills';
import { resourceScopeId, useResourceAuthority } from '../data/resourceQuery';
import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { useCmaClient, useProfileViewsClient } from '../api/context';
import type { AgentSkillsView } from '../api/client';
import { AgentSkillsError } from '../api/rest/agentSkills';
import { catalogFailure } from '../profiles/catalogFailure';
import { SkillCatalogAuthorization, SkillCatalogFailure } from './SkillCatalogAuthorization';
import { useSkillCatalog } from './useSkillCatalog';
import { isSkillVersion } from '../profiles/validation';
import { Button } from '../ui/Button';
import { Badge } from '../ui/Badge';
import { Card } from '../ui/Card';
import { ListRow } from '../ui/ListRow';
import { Section } from '../ui/Section';
import { EmptyState } from '../ui/EmptyState';
import { SkeletonRows } from '../ui/Skeleton';
import { deletionDisplayName } from '../deletionDisplayName';
import { installedSkillsUnreported } from '../sandbox/environmentDisplay';
import { IconChevronRightOutline14 } from '../ui/icons';
import { Input } from '../ui/Input';
import { Modal } from '../ui/Modal';
import { Picker } from '../ui/Picker';
import { skillVersionOptions } from './skillVersionOptions';
const skillStatus = {
  installed: 'Installed',
  pending: 'Installing…',
  failed: 'Installation failed',
};
const readFailure = 'Skill installation status could not be loaded.';
type InstallIntent = { readonly id: string; readonly version: string; readonly key: string };
type Installation =
  | { readonly kind: 'idle' }
  | { readonly kind: 'sending'; readonly intent: InstallIntent }
  | { readonly kind: 'uncertain'; readonly intent: InstallIntent; readonly message: string }
  | { readonly kind: 'refused'; readonly message: string };

function installRefusal(status: number) {
  switch (status) {
    case 401:
      return 'Sign in again to install skills.';
    case 403:
      return 'You do not have permission to install skills on this Agent.';
    case 409:
      return 'The installation request was declined. When the Agent is ready, use Install to start a new request.';
    case 400:
    case 404:
    case 422:
      return 'The installation request was declined. Check the selected skill and version.';
    default:
      return undefined;
  }
}
export type SkillSummary = AgentSkillsView | 'unavailable';
export type ObserveSkillSummary = (agentId: string, summary?: SkillSummary) => void;

interface SkillsSettingsProps {
  readonly onSkillSummary?: ObserveSkillSummary;
  readonly readActive?: boolean;
  readonly catalogOpen?: boolean;
  readonly catalogDrawerFor?: string;
  readonly workspaceLabel?: string;
  readonly workspaceSection?: boolean;
  readonly onClose?: () => void;
  readonly agentId: string;
  readonly viewerId?: string;
  readonly active: boolean;
  readonly busy: boolean;
}
export function SkillsSettings(props: SkillsSettingsProps) {
  const client = useCmaClient();
  const { epoch, subject, session } = useResourceAuthority();
  const sources = [resourceScopeId(client), resourceScopeId(session)];
  const scope = [props.agentId, props.viewerId ?? subject, epoch, ...sources];
  return <SkillsSettingsForm key={JSON.stringify(scope)} {...props} />;
}
function SkillsSettingsForm({
  agentId,
  viewerId,
  active,
  busy,
  catalogOpen = false,
  catalogDrawerFor,
  workspaceLabel,
  workspaceSection,
  onClose,
  onSkillSummary,
  readActive = active,
}: SkillsSettingsProps) {
  const environment = catalogDrawerFor !== undefined;
  const client = useCmaClient();
  const catalog = useProfileViewsClient()?.authoring;
  const [lastSaved, setSaved] = useState<AgentSkillsView>();
  const { subject, enabled } = useResourceAuthority();
  const authorized =
    enabled && (subject === undefined || viewerId === undefined || subject === viewerId);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const catalogState = useSkillCatalog(
    catalog,
    active && authorized && (catalogDrawerFor === undefined || drawerOpen),
    agentId,
    viewerId,
  );
  const { entries, query, next } = catalogState;
  const catalogError =
    catalogState.phase === 'failed' ? catalogFailure(catalogState.failure) : undefined;
  const catalogSearch = useRef<HTMLInputElement>(null);
  const catalogSearchId = useId();
  const catalogSummary = useRef<HTMLElement>(null);
  const catalogStatus = !catalog
    ? 'The Ornn catalog is unavailable from this connection.'
    : catalogState.phase === 'loading'
      ? 'Loading available skills…'
      : catalogError
        ? ''
        : entries.length === 0
          ? 'No matching Ornn skills.'
          : `${entries.length} ${entries.length === 1 ? 'skill' : 'skills'} loaded`;
  const [versions, setVersions] = useState<Record<string, string>>({});
  const installCommand = useSessionMutation({
    send: (skill: { id: string; version: string }, options) => {
      if (!client.installAgentSkill) throw new Error('Skill installation is unavailable.');
      return client.installAgentSkill(agentId, skill, options);
    },
  });
  const sending = installCommand.isPending;
  const [installation, setInstallation] = useState<Installation>({ kind: 'idle' });
  const intent = 'intent' in installation ? installation.intent : undefined;
  const mutation = useRef<object | undefined>(undefined);
  useEffect(
    () => () => {
      mutation.current = undefined;
    },
    [],
  );
  const { observation, refresh } = useInstalledSkills(
    client,
    agentId,
    viewerId,
    readActive && authorized,
    !!lastSaved?.pending || intent !== undefined,
  );
  const current = observation.kind === 'ready' ? observation.result.value : undefined;
  const observed = current?.kind === 'authorized' ? current.value : undefined;
  const failed = observation.kind === 'error' || current?.kind === 'failure';
  const saved = authorized && observed ? (lastSaved ?? observed) : undefined;
  const summary = failed || !authorized || !client.readAgentSkills ? 'unavailable' : saved;
  useLayoutEffect(() => {
    if (!onSkillSummary) return;
    onSkillSummary(agentId, summary);
    return () => onSkillSummary(agentId);
  }, [agentId, onSkillSummary, summary]);
  const [previousObservation, setPreviousObservation] = useState<AgentSkillsView>();
  if (observed !== previousObservation) {
    setPreviousObservation(observed);
    if (observed) setSaved(observed);
    if (
      intent &&
      observed?.items.some(
        (item) =>
          item.id === intent.id && item.version === intent.version && item.status !== 'failed',
      )
    )
      setInstallation({ kind: 'idle' });
  }
  useLayoutEffect(() => {
    if (intent === undefined) mutation.current = undefined;
  }, [intent]);
  const previous = useRef({ active, busy });
  useEffect(() => {
    const changed = previous.current;
    previous.current = { active, busy };
    if (active && (changed.busy !== busy || (!changed.active && intent))) refresh('event');
  }, [active, busy, intent, refresh]);
  const writeBlocked =
    !active || busy || !saved?.can_install || saved.pending || !client.installAgentSkill;
  const install = async (id: string, version: string) => {
    if (writeBlocked || mutation.current) return;
    if (
      !intent &&
      (!catalogState.selectable ||
        !isSkillVersion(version) ||
        !entries.some((entry) => entry.id === id && entry.versions.includes(version)))
    )
      return;
    const retained = intent ?? { id, version, key: crypto.randomUUID() };
    const operation = {};
    mutation.current = operation;
    setInstallation({ kind: 'sending', intent: retained });
    try {
      const result = await installCommand.run(
        { id: retained.id, version: retained.version },
        retained.key,
      );
      if (mutation.current !== operation) return;
      setSaved(result);
      setInstallation({ kind: 'idle' });
      refresh('mutation');
    } catch (cause) {
      if (
        mutation.current === operation &&
        !(cause instanceof DOMException && cause.name === 'AbortError')
      ) {
        const refusal =
          cause instanceof AgentSkillsError ? installRefusal(cause.status) : undefined;
        setInstallation(
          refusal
            ? { kind: 'refused', message: refusal }
            : {
                kind: 'uncertain',
                intent: retained,
                message:
                  cause instanceof Error && !environment
                    ? cause.message
                    : 'Installation could not be confirmed. Retry the same request.',
              },
        );
      }
    } finally {
      if (mutation.current === operation) mutation.current = undefined;
    }
  };
  const installUnavailable = saved && !saved.can_install && !saved.pending;
  const cannotInstall = writeBlocked || sending || intent !== undefined;
  const disabled = cannotInstall || !catalogState.selectable;
  const nameOf = (id: string, name?: string) => {
    const label = name ?? entries.find((entry) => entry.id === id)?.name;
    return environment ? deletionDisplayName(label, id, 'Skill') : (label ?? id);
  };
  const catalogContent = (
    <div className={styles.skillCatalog}>
      <label htmlFor={catalogSearchId}>Available Ornn skills</label>
      <Input
        ref={catalogSearch}
        id={catalogSearchId}
        aria-label="Search available Ornn skills"
        value={query}
        disabled={!active || !catalog || !catalogState.loaded}
        readOnly={!catalogState.searchEnabled}
        onChange={(event) => catalogState.search(event.target.value)}
      />
      <AsyncStatus
        as="p"
        live="polite"
        aria-atomic="true"
        className={catalogStatus ? undefined : 'sr-only'}
      >
        {catalogStatus}
      </AsyncStatus>
      {catalogError ? (
        <SkillCatalogFailure
          failure={catalogError}
          showDiagnostics={!environment}
          waiting={catalogState.waiting}
        >
          {catalogError.retry ? (
            <Button
              variant="primary"
              disabled={catalogState.waiting}
              onClick={(event) => {
                if (event.currentTarget === document.activeElement) {
                  if (catalogState.loaded) recoverFocus(catalogSearch.current);
                  else recoverFocus(catalogSummary.current);
                }
                catalogState.retry();
              }}
            >
              {catalogState.cursor === undefined ? 'Retry Ornn catalog' : 'Retry skill page'}
            </Button>
          ) : null}
          {catalogError.kind === 'service_authorization' && viewerId ? (
            <SkillCatalogAuthorization agentId={agentId} owner={viewerId} />
          ) : null}
          {onClose || catalogDrawerFor ? (
            <Button onClick={onClose ?? (() => setDrawerOpen(false))}>Cancel</Button>
          ) : null}
        </SkillCatalogFailure>
      ) : null}
      <ul
        className={styles.catalogEntries}
        aria-label="Available Ornn skills"
        aria-busy={catalogState.phase === 'loading'}
      >
        {entries.map((entry) => {
          const existing = saved?.items.find((item) => item.id === entry.id);
          const { options, version, hasPublishedVersion } = skillVersionOptions(
            entry.versions,
            versions[entry.id],
            existing?.version,
            environment,
          );
          const name = nameOf(entry.id, entry.name);
          const description =
            existing?.status === 'failed'
              ? 'This installation failed. This Agent cannot retry or replace this skill.'
              : !hasPublishedVersion
                ? 'No published release is available.'
                : environment
                  ? undefined
                  : entry.description;
          return (
            <li key={entry.id}>
              <Card layout="list">
                <ListRow
                  layout="stacked"
                  title={name}
                  description={description}
                  trailing={
                    <div className={styles.skillActions}>
                      <Picker
                        label={`Version for ${name}`}
                        size="responsive"
                        value={version}
                        options={options}
                        disabled={disabled || !hasPublishedVersion || existing !== undefined}
                        onChange={(value) =>
                          setVersions((current) => ({ ...current, [entry.id]: value }))
                        }
                      />
                      <Button
                        size="responsive"
                        disabled={disabled || !version || existing !== undefined}
                        aria-label={`Install ${name}`}
                        onClick={() => void install(entry.id, version)}
                      >
                        {existing ? skillStatus[existing.status] : 'Install'}
                      </Button>
                    </div>
                  }
                />
              </Card>
            </li>
          );
        })}
      </ul>
      {next ? (
        <Button
          size="sm"
          disabled={catalogState.phase !== 'ready'}
          onClick={(event) => {
            if (event.currentTarget === document.activeElement) recoverFocus(catalogSearch.current);
            catalogState.more();
          }}
        >
          More Ornn skills
        </Button>
      ) : null}
    </div>
  );
  const installFeedback = (
    <>
      {'message' in installation && <p role="alert">{installation.message}</p>}
      {installation.kind === 'uncertain' && !sending ? (
        <Button
          size="sm"
          disabled={writeBlocked}
          onClick={() => void install(installation.intent.id, installation.intent.version)}
        >
          Retry installation
        </Button>
      ) : null}
    </>
  );
  const content = (
    <>
      {saved?.items.length ? (
        <ul className={styles.installedSkills} aria-label="Agent skill status" aria-live="polite">
          {saved.items.map((item) => {
            const version =
              environment && !isSkillVersion(item.version) ? 'Version unavailable' : item.version;
            const detail = `${version} · ${skillStatus[item.status]}`;
            return (
              <li key={item.id}>
                <ListRow
                  title={nameOf(item.id, item.name)}
                  description={
                    environment ? (
                      <Badge tone={item.status === 'failed' ? 'warning' : 'active'}>{detail}</Badge>
                    ) : (
                      detail
                    )
                  }
                />
                {item.error && (
                  <p role="alert">
                    {environment ? 'This skill could not be installed.' : item.error}
                  </p>
                )}
              </li>
            );
          })}
        </ul>
      ) : saved ? (
        <EmptyState
          title={environment ? 'No skills installed' : 'No additional skills installed.'}
          description={environment && 'Add a skill to make it available in this workspace.'}
        />
      ) : failed ? null : client.readAgentSkills ? (
        environment ? (
          <SkeletonRows rows={1} label="Loading skills" />
        ) : (
          <AsyncStatus as="p" live="polite">
            Loading Agent skills…
          </AsyncStatus>
        )
      ) : (
        <p>Skill installation is unavailable from this connection.</p>
      )}
      {saved?.pending && (
        <AsyncStatus as="p" live="polite">
          Waiting for the Agent to confirm installation.
        </AsyncStatus>
      )}
      {installUnavailable && !busy ? (
        <p>
          {environment
            ? 'This task cannot install skills right now.'
            : (saved.unavailable_reason ??
              'This Agent runtime does not support installing skills yet.')}
        </p>
      ) : null}
      {busy && (
        <p>Skills can be installed when the Agent is ready and its current turn has finished.</p>
      )}
      {failed && (
        <Alert
          tone="error"
          title={environment ? installedSkillsUnreported.title : readFailure}
          actions={
            <Button size="sm" disabled={sending} onClick={() => refresh('user')}>
              Refresh skill status
            </Button>
          }
        >
          {environment ? installedSkillsUnreported.description : undefined}
        </Alert>
      )}
      {!failed && installUnavailable && (
        <Button size="sm" disabled={sending} onClick={() => refresh('user')}>
          Refresh skill status
        </Button>
      )}
      {(!environment || !drawerOpen) && installFeedback}
      {catalogDrawerFor === undefined ? (
        <details className={styles.skillDisclosure} open={catalogOpen || undefined}>
          <summary ref={catalogSummary}>
            Add skills
            <span aria-hidden="true">
              <IconChevronRightOutline14 />
            </span>
          </summary>
          {catalogContent}
        </details>
      ) : (
        <Modal
          open={active && drawerOpen}
          onClose={() => setDrawerOpen(false)}
          title={`Add skill to ${catalogDrawerFor}`}
          placement="modal--drawer"
        >
          {installFeedback}
          {catalogContent}
        </Modal>
      )}
    </>
  );
  return catalogDrawerFor === undefined ? (
    <section className={styles.skillsPanel} aria-label="Agent skills">
      <h2>Skills</h2>
      {content}
    </section>
  ) : (
    <Section
      title={workspaceSection ? 'Skills by workspace' : (workspaceLabel ?? catalogDrawerFor)}
      headingLevel={workspaceSection ? 'h2' : workspaceLabel ? 'h3' : 'h4'}
      description={workspaceSection ? workspaceLabel : undefined}
      actions={
        <Button
          size="responsive"
          variant="outline"
          aria-label={`Add skill to ${catalogDrawerFor}`}
          disabled={cannotInstall}
          onClick={() => setDrawerOpen(true)}
        >
          Add skill
        </Button>
      }
    >
      <Card layout={saved?.items.length === 0 ? 'list' : 'body'}>
        <div className={styles.skillsPanel}>{content}</div>
      </Card>
    </Section>
  );
}

import { useCommand } from '../data/command';
import { recoverFocus } from '../ui/plate';
import { AsyncStatus } from '../ui/AsyncStatus';
import { observeRead } from './transport/readObserver';
import { retrySchedule } from './transport/readRetry';
import { useEffect, useEffectEvent, useRef, useState } from 'react';
import { useCmaClient, useProfileViewsClient } from '../api/context';
import { useAgentDetailRequest } from '../data/agentDetails/request';
import type { AgentSkillsView } from '../api/client';
import { AgentSkillsError } from '../api/rest/agentSkills';
import { catalogFailure } from '../profiles/catalogFailure';
import { SkillCatalogAuthorization } from './SkillCatalogAuthorization';
import { useSkillCatalog } from './useSkillCatalog';
import { isSkillVersion } from '../profiles/validation';
import { Button } from '../ui/Button';
import { IconChevronRightOutline14, IconWarningOutline16 } from '../ui/icons';
import { Input } from '../ui/Input';
import { Modal } from '../ui/Modal';
import { Picker } from '../ui/Picker';
import './SkillsSettings.css';

interface SkillsSettingsProps {
  readonly catalogOpen?: boolean;
  readonly catalogDrawerFor?: string;
  readonly onClose?: () => void;
  readonly agentId: string;
  readonly viewerId?: string;
  readonly active: boolean;
  readonly busy: boolean;
}

export function SkillsSettings(props: SkillsSettingsProps) {
  return <SkillsSettingsForm key={JSON.stringify([props.viewerId, props.agentId])} {...props} />;
}

function SkillsSettingsForm({
  agentId,
  viewerId,
  active,
  busy,
  catalogOpen = false,
  catalogDrawerFor,
  onClose,
}: SkillsSettingsProps) {
  const client = useCmaClient();
  const readDetail = useAgentDetailRequest(agentId, viewerId);
  const catalog = useProfileViewsClient()?.authoring;
  const [saved, setSaved] = useState<AgentSkillsView>();
  const [statusError, setStatusError] = useState<string>();
  const [reload, setReload] = useState(0);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const catalogState = useSkillCatalog(
    catalog,
    active && (catalogDrawerFor === undefined || drawerOpen),
    agentId,
    viewerId,
  );
  const { entries, query, next } = catalogState;
  const catalogLoading = catalogState.phase === 'loading';
  const catalogError =
    catalogState.phase === 'failed' ? catalogFailure(catalogState.failure) : undefined;
  const catalogSearch = useRef<HTMLInputElement>(null);
  const catalogSummary = useRef<HTMLElement>(null);
  const catalogStatus = !catalog
    ? 'The Ornn catalog is unavailable from this connection.'
    : catalogLoading
      ? 'Loading available skills…'
      : catalogError
        ? ''
        : entries.length === 0
          ? 'No matching Ornn skills.'
          : `${entries.length} ${entries.length === 1 ? 'skill' : 'skills'} loaded`;
  const [versions, setVersions] = useState<Record<string, string>>({});
  const installCommand = useCommand({
    send: (skill: { id: string; version: string }, options) => {
      if (!client.installAgentSkill) throw new Error('Skill installation is unavailable.');
      return client.installAgentSkill(agentId, skill, options);
    },
  });
  const sending = installCommand.isPending;
  const [installation, setInstallation] = useState<{
    intent?: { id: string; version: string; key: string };
    error?: string;
  }>({});
  const { intent, error: installError } = installation;
  const observingInstall = useEffectEvent(() => saved?.pending || intent !== undefined);
  const mutation = useRef<object | undefined>(undefined);
  useEffect(
    () => () => {
      mutation.current = undefined;
    },
    [],
  );
  useEffect(() => {
    if (!active || !client.readAgentSkills) return;
    let failures = 0;
    const observer = observeRead(async (signal) => {
      try {
        const value = await readDetail('installed-skills', signal, (current) =>
          client.readAgentSkills!(agentId, { signal: current }),
        );
        if (signal.aborted) return;
        setSaved(value);
        setStatusError(undefined);
        setInstallation((current) =>
          current.intent &&
          value.items.some(
            (item) =>
              item.id === current.intent?.id &&
              item.version === current.intent.version &&
              item.status !== 'failed',
          )
            ? {}
            : current,
        );
        failures = 0;
        if (value.pending) return { next: 1000, cooldown: 1000 };
        if (!value.can_install) return { cooldown: 1000 };
      } catch (cause) {
        if (signal.aborted) return;
        setStatusError(
          cause instanceof Error ? cause.message : 'Skill installation status could not be loaded.',
        );
        const schedule = retrySchedule(cause, ++failures);
        if (
          failures >= 3 &&
          cause instanceof AgentSkillsError &&
          cause.status === 503 &&
          cause.code === 'agent_owner_unavailable' &&
          !observingInstall()
        ) {
          // An Agent can lack an owner indefinitely. Focus or explicit refresh can retry.
          return { cooldown: schedule.cooldown, failed: true };
        }
        return schedule;
      }
    });
    return () => observer.dispose();
  }, [active, agentId, busy, client, reload, readDetail]);
  const install = async (id: string, version: string) => {
    if (
      !active ||
      mutation.current ||
      busy ||
      saved?.pending ||
      !saved?.can_install ||
      !client.installAgentSkill
    )
      return;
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
    setInstallation({ intent: retained });
    try {
      const result = await installCommand.run(
        { id: retained.id, version: retained.version },
        retained.key,
      );
      if (mutation.current !== operation) return;
      setSaved(result);
      setInstallation({});
      setReload((value) => value + 1);
    } catch (cause) {
      if (
        mutation.current === operation &&
        !(cause instanceof DOMException && cause.name === 'AbortError')
      ) {
        setInstallation((current) => ({
          intent:
            cause instanceof AgentSkillsError &&
            [400, 401, 403, 404, 409, 422].includes(cause.status)
              ? undefined
              : current.intent,
          error: current.intent
            ? cause instanceof Error
              ? cause.message
              : 'Installation could not be confirmed. Retry the same request.'
            : undefined,
        }));
      }
    } finally {
      if (mutation.current === operation) mutation.current = undefined;
    }
  };
  const installUnavailable = saved && !saved.pending && !saved.can_install;
  const cannotInstall =
    !active ||
    statusError !== undefined ||
    busy ||
    sending ||
    intent !== undefined ||
    !saved?.can_install ||
    saved.pending ||
    !client.installAgentSkill;
  const disabled = cannotInstall || !catalogState.selectable;
  const nameOf = (id: string, name?: string) =>
    name ?? entries.find((entry) => entry.id === id)?.name ?? id;
  const catalogContent = (
    <div className="agent-skills__catalog">
      <label htmlFor={`agent-skill-search-${agentId}`}>Available Ornn skills</label>
      <Input
        ref={catalogSearch}
        id={`agent-skill-search-${agentId}`}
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
        <div className="agent-skills__catalog-failure" role="alert">
          <span aria-hidden="true">
            <IconWarningOutline16 size={24} />
          </span>
          <h3>Couldn’t load the skills catalog</h3>
          <p>{catalogError.message}</p>
          <div className="agent-skills__catalog-diagnostics">
            {catalogError.status === undefined ? null : <p>HTTP status: {catalogError.status}</p>}
            {catalogError.code === undefined ? null : <p>Code: {catalogError.code}</p>}
            {catalogError.requestId === undefined ? null : (
              <p>Request ID: {catalogError.requestId}</p>
            )}
          </div>
          {catalogState.waiting ? (
            <AsyncStatus as="p" live="polite">
              Waiting before another catalog request is allowed.
            </AsyncStatus>
          ) : null}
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
        </div>
      ) : null}
      <ul
        className="agent-skills__entries"
        aria-label="Available Ornn skills"
        aria-busy={catalogLoading && catalog !== undefined}
      >
        {entries.map((entry) => {
          const available = entry.versions.filter(isSkillVersion);
          const existing = saved?.items.find((item) => item.id === entry.id);
          const selected = versions[entry.id];
          const version =
            existing?.version ??
            (selected && available.includes(selected) ? selected : (available[0] ?? ''));
          const description =
            existing?.status === 'failed'
              ? 'This installation failed. This Agent cannot retry or replace this skill.'
              : available.length === 0
                ? 'No published release is available.'
                : entry.description;
          return (
            <li key={entry.id}>
              <strong title={entry.name}>{entry.name}</strong>
              <p title={description}>{description ?? '\u00a0'}</p>
              <div className="agent-skills__actions">
                <Picker
                  label={`Version for ${entry.name}`}
                  size="sm"
                  value={version}
                  options={[
                    ...(existing && !available.includes(existing.version)
                      ? [
                          {
                            value: existing.version,
                            label: existing.version,
                            unavailable: 'Saved version is not in the available catalog.',
                          },
                        ]
                      : []),
                    ...available.map((value) => ({ value, label: value })),
                  ]}
                  disabled={disabled || available.length === 0 || existing !== undefined}
                  onChange={(value) =>
                    setVersions((current) => ({ ...current, [entry.id]: value }))
                  }
                />
                <Button
                  size="sm"
                  disabled={disabled || !version || existing !== undefined}
                  aria-label={`Install ${entry.name}`}
                  onClick={() => void install(entry.id, version)}
                >
                  {existing?.status === 'installed'
                    ? 'Installed'
                    : existing?.status === 'pending'
                      ? 'Installing…'
                      : existing?.status === 'failed'
                        ? 'Installation failed'
                        : 'Install'}
                </Button>
              </div>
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
  return (
    <section className="agent-skills" aria-label="Agent skills">
      <h2>Skills</h2>
      {saved ? (
        saved.items.length ? (
          <ul
            className="agent-skills__installed"
            aria-label="Agent skill status"
            aria-live="polite"
          >
            {saved.items.map((item) => (
              <li key={item.id}>
                <strong title={nameOf(item.id, item.name)}>{nameOf(item.id, item.name)}</strong>
                <span title={`${item.version} · ${item.status}`}>
                  {item.version} ·{' '}
                  {item.status === 'installed'
                    ? 'Installed'
                    : item.status === 'pending'
                      ? 'Installing…'
                      : 'Installation failed'}
                </span>
                {item.error ? (
                  <p role="alert" title={item.error}>
                    {item.error}
                  </p>
                ) : null}
              </li>
            ))}
          </ul>
        ) : (
          <p>No additional skills installed.</p>
        )
      ) : statusError ? null : client.readAgentSkills ? (
        <AsyncStatus as="p" live="polite">
          Loading Agent skills…
        </AsyncStatus>
      ) : (
        <p>Skill installation is unavailable from this connection.</p>
      )}
      {saved?.pending ? (
        <AsyncStatus as="p" live="polite">
          Waiting for the Agent to confirm installation.
        </AsyncStatus>
      ) : null}
      {installUnavailable && !busy ? (
        <p>
          {saved.unavailable_reason ?? 'This Agent runtime does not support installing skills yet.'}
        </p>
      ) : null}
      {busy ? (
        <p>Skills can be installed when the Agent is ready and its current turn has finished.</p>
      ) : null}
      {statusError || installUnavailable ? (
        <div className="agent-skills__failure" role={statusError ? 'alert' : undefined}>
          {statusError && <p>{statusError}</p>}
          <Button size="sm" disabled={sending} onClick={() => setReload((value) => value + 1)}>
            Refresh skill status
          </Button>
        </div>
      ) : null}
      {installError ? <p role="alert">{installError}</p> : null}
      {intent && !sending ? (
        <Button
          size="sm"
          disabled={busy || saved?.pending || !saved?.can_install}
          onClick={() => void install(intent.id, intent.version)}
        >
          Retry installation
        </Button>
      ) : null}
      {catalogDrawerFor === undefined ? (
        <details className="agent-skills__add" open={catalogOpen || undefined}>
          <summary ref={catalogSummary}>
            Add skills
            <span aria-hidden="true">
              <IconChevronRightOutline14 />
            </span>
          </summary>
          {catalogContent}
        </details>
      ) : (
        <>
          <Button
            size="sm"
            aria-label={`Add skill to ${catalogDrawerFor}`}
            disabled={cannotInstall}
            onClick={() => setDrawerOpen(true)}
          >
            Add skill
          </Button>
          <Modal
            open={active && drawerOpen}
            onClose={() => setDrawerOpen(false)}
            title={`Add skill to ${catalogDrawerFor}`}
            placement="modal--drawer"
          >
            {catalogContent}
          </Modal>
        </>
      )}
    </section>
  );
}

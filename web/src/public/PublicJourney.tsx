import { createRequestCancellation } from '../api-client/cancellation';
import { useBootstrapRead } from '../data/bootstrapRead';
import { usePublicAdmissionMutation } from '../data/triggers/publicAdmission';
import { LaunchSubjectUnverifiedError } from '@cma/client';
import { Presence } from '../ui/Presence';
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import {
  ApiError,
  repeatChoiceFrom,
  type ExistingLaunchAgent,
  type LaunchRepeatChoice,
  type TriggerPreview,
} from '@cma/client';
import { useAuth } from '../auth/context';
import {
  checkCredentialRecoveryOwner,
  CredentialAccountError,
  credentialSetupMessage,
  needsSandboxCredentialSetup,
} from '../auth/credentialSetup';
import { SandboxCredentialSetup } from '../auth/SandboxCredentialSetup';
import type { SignInOptions } from '../auth/types';
import { pixelBrand } from '../assets/brand/pixel/identity';
import { useBrandTheme } from '../brand/AgentMascot';
import { parseRoute, routePath, type AppRoute, type AppRouter } from '../routing/routes';
import { Button } from '../ui/Button';
import type { ActionOutcome } from '../ui/actions/types';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import { publicCopy } from '../vocabulary/needs';
import { refusalSentence } from '../vocabulary/errors';
import type { PublicClient } from './client';
import {
  AdmissionRecoveryError,
  admit,
  isSettledQuotaRefusal,
  isUnsettledCommand,
} from './admission';
import {
  createIntent,
  forgetIntent,
  IntentConflictError,
  readIntent,
  writeIntent,
  type BrowserIntent,
} from './intent';
import { Landing } from './Landing';
import { Progress } from './Progress';
import { RepeatChoice } from './RepeatChoice';
import './Public.css';
import { BrandLoading } from '../landing/LandingCharacter';

export type PublicRoute = Extract<AppRoute, { kind: 'public_trigger' | 'launch' }>;

export function PublicJourney({
  client,
  route,
  onNavigate,
}: {
  readonly client: PublicClient;
  readonly route: PublicRoute;
  readonly onNavigate: AppRouter['navigate'];
}) {
  const lockup = pixelBrand.lockup[useBrandTheme()];
  const auth = useAuth();
  return (
    <div className="public-frame">
      <div className="public-axis">
        <header>
          <a className="public-brand" href="/" aria-label="CMA">
            <img src={lockup} alt="CMA" />
          </a>
        </header>
        <main>
          {route.kind === 'public_trigger' ? (
            <Entry key={routePath(route)} client={client} route={route} onNavigate={onNavigate} />
          ) : auth.state.status === 'authenticated' ? (
            <Progress
              key={route.launchId}
              client={client}
              id={route.launchId}
              owner={auth.state.user.id}
              onNavigate={onNavigate}
            />
          ) : auth.state.status === 'anonymous' ? (
            <Button variant="primary" onClick={() => void auth.signIn(routePath(route))}>
              {publicCopy.signIn}
            </Button>
          ) : (
            <BrandLoading label={publicCopy.loading} />
          )}
        </main>
      </div>
    </div>
  );
}

function Entry({
  client,
  route,
  onNavigate,
}: {
  readonly client: PublicClient;
  readonly route: Extract<PublicRoute, { kind: 'public_trigger' }>;
  readonly onNavigate: AppRouter['navigate'];
}) {
  const { state, signIn } = useAuth();
  const [preview, setPreview] = useState<TriggerPreview>();
  const [previewMissing, setPreviewMissing] = useState(false);
  const [intent, setIntent] = useState<BrowserIntent | undefined>(() =>
    readIntent(routePath(route)),
  );
  const [error, setError] = useState<string | undefined>(
    intent?.credentialRecovery === undefined ? undefined : credentialSetupMessage,
  );
  const signInRequest = useRef<{ path: string; options?: SignInOptions } | undefined>(undefined);
  const beginSignIn = async (): Promise<ActionOutcome> => {
    const selected = signInRequest.current;
    if (selected === undefined) return { kind: 'rejected', message: publicCopy.signIn };
    await signIn(selected.path, selected.options);
    return { kind: 'succeeded', message: publicCopy.signIn };
  };
  const signInAction = useAsyncAction({
    availability: { allowed: true },
    execute: beginSignIn,
    reconcile: beginSignIn,
    pendingLabel: publicCopy.signIn,
    unknownMessage: publicCopy.signIn,
    reportUnexpectedError: (cause) => setError(refusalSentence(cause)),
  });
  const [blockedOwner, setBlockedOwner] = useState<string>();
  const [conflict, setConflict] = useState<IntentConflictError>();
  const storageFailure = useCallback((cause: unknown) => {
    if (cause instanceof IntentConflictError) {
      setConflict(cause);
      setError(cause.message);
    } else setError(publicCopy.storageUnavailable);
  }, []);
  const {
    isPending,
    variables: pending,
    mutateAsync: runSubmission,
  } = usePublicAdmissionMutation();
  const [automatic, setAutomatic] = useState(false);
  const entryRequest = useRef<ReturnType<PublicClient['requests']['entryIntent']> | undefined>(
    undefined,
  );
  const entryApplied = useRef(false);
  const signingIn = useRef(false);
  const [needsSignIn, setNeedsSignIn] = useState(intent?.credentialRecovery !== undefined);
  const [existing, setExisting] = useState<ExistingLaunchAgent>();
  const [revision, setRevision] = useState(0);
  const owner = state.status === 'authenticated' ? state.user.id : undefined;
  const recoveryBlocked = conflict !== undefined || (owner !== undefined && blockedOwner === owner);
  const credentialReturnTo = routePath(route);
  const allowed =
    state.status === 'authenticated' && state.user.capabilities.includes('launch_triggers');
  const attempted = useRef(new Set<string>());
  const submission = useRef<AbortController | undefined>(undefined);
  const busy =
    signInAction.busy ||
    (isPending &&
      pending !== undefined &&
      pending.owner === owner &&
      pending.client === client &&
      allowed &&
      !pending.signal.aborted);
  useLayoutEffect(() => () => submission.current?.abort(), [allowed, client, owner]);
  useEffect(() => {
    document.title = preview === undefined ? 'CMA' : publicCopy.pageTitle(preview.title);
  }, [preview]);
  const settle = useCallback(
    async (selected: BrowserIntent, owner: string, signal: AbortSignal) => {
      try {
        const subject = selected.owner ?? owner;
        await checkCredentialRecoveryOwner(
          selected.credentialRecovery === undefined ? undefined : subject,
          signal,
        );
        if (signal.aborted) return;
        const result = await admit(client, selected, subject);
        if (signal.aborted) return;
        forgetIntent(selected.id);
        onNavigate({ kind: 'launch', launchId: result.id }, { replace: true });
      } catch (cause) {
        if (signal.aborted) return;
        if (cause instanceof IntentConflictError) {
          storageFailure(cause);
          return;
        }
        if (cause instanceof AdmissionRecoveryError) {
          setBlockedOwner(owner);
          setError(cause.message);
          return;
        }
        if (cause instanceof ApiError && cause.code === 'idempotency_key_reused') {
          setBlockedOwner(owner);
          setError(
            'The saved request does not match the recorded request. Your choices are saved. Contact your CMA administrator to check the original result.',
          );
          try {
            writeIntent({
              ...selected,
              owner: selected.owner ?? owner,
              submitted: true,
              recoveryRequired: true,
            });
          } catch {
            setError(publicCopy.storageUnavailable);
          }
          return;
        }
        if (cause instanceof ApiError && cause.code === 'command_subject_mismatch') {
          setIntent(readIntent(selected.path) ?? selected);
          setNeedsSignIn(true);
          setError(
            'Sign in with the same CMA account that made this request. Your original request is saved.',
          );
          return;
        }
        if (cause instanceof LaunchSubjectUnverifiedError) {
          setError(cause.message);
          return;
        }
        let repeat: ExistingLaunchAgent | undefined;
        try {
          repeat = repeatChoiceFrom(cause);
        } catch {
          repeat = undefined;
        }
        if (repeat !== undefined) {
          forgetIntent(selected.id);
          setExisting(repeat);
        } else {
          setError(refusalSentence(cause, isUnsettledCommand(cause)));
          const refused = needsSandboxCredentialSetup(cause);
          setNeedsSignIn(refused || cause instanceof CredentialAccountError);
          if (refused) {
            const retained: BrowserIntent = {
              ...selected,
              owner: selected.owner ?? owner,
              credentialRecovery: 'refused',
            };
            setIntent(retained);
            try {
              writeIntent(retained);
            } catch {
              setError(publicCopy.storageUnavailable);
            }
          } else if (!isUnsettledCommand(cause)) {
            forgetIntent(selected.id);
            if (isSettledQuotaRefusal(cause)) {
              // The original entry gesture cannot start another request after a settled refusal.
              entryApplied.current = true;
              setIntent(undefined);
            }
          }
        }
      }
    },
    [client, onNavigate, storageFailure],
  );
  const submit = useCallback(
    async (selected: BrowserIntent) => {
      if (owner === undefined || !allowed) return;
      submission.current?.abort();
      const controller = createRequestCancellation();
      submission.current = controller;
      setError(undefined);
      await runSubmission({
        owner,
        client,
        signal: controller.signal,
        settle: () => settle(selected, owner, controller.signal),
      }).catch((cause) => {
        if (!controller.signal.aborted) setError(refusalSentence(cause));
      });
    },
    [allowed, client, owner, runSubmission, settle],
  );
  const read = useBootstrapRead();
  useEffect(() => {
    const request = read((signal) => client.requests.preview(route.publicId, { signal }));
    void request.result.then(
      (value) => {
        if (!request.cancelled) setPreview(value);
      },
      (cause: unknown) => {
        if (request.cancelled) return;
        setPreviewMissing(
          cause instanceof ApiError && cause.status === 404 && cause.code === 'trigger_not_found',
        );
        setError(refusalSentence(cause));
      },
    );
    return request.cancel;
  }, [client, route.publicId, revision, read]);
  useEffect(() => {
    if (
      preview?.availability !== 'published' ||
      preview.always_review !== false ||
      intent !== undefined
    )
      return;
    let live = true;
    entryRequest.current ??= client.requests.entryIntent(route.publicId);
    void entryRequest.current.then(
      (entry) => {
        if (
          !live ||
          entryApplied.current ||
          !entry.accepted ||
          entry.placement_id !== route.placementId
        )
          return;
        entryApplied.current = true;
        try {
          const selected = createIntent(route);
          setAutomatic(true);
          setIntent(selected);
        } catch (cause) {
          storageFailure(cause);
        }
      },
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, [client, intent, preview?.always_review, preview?.availability, route, storageFailure]);
  useEffect(() => {
    if (!automatic || intent === undefined || state.status !== 'anonymous' || signingIn.current)
      return;
    signingIn.current = true;
    void signIn(intent.path);
  }, [automatic, intent, signIn, state.status]);
  useEffect(() => {
    if (
      preview?.availability !== 'published' ||
      intent === undefined ||
      intent.credentialRecovery !== undefined ||
      owner === undefined ||
      (intent.owner !== undefined && intent.owner !== owner) ||
      !allowed ||
      needsSignIn
    )
      return;
    let live = true;
    void Promise.resolve().then(() => {
      const slot = `${owner}:${intent.key}`;
      if (!live || attempted.current.has(slot)) return;
      const saved = readIntent(intent.path);
      if (
        saved?.id !== intent.id ||
        saved.key !== intent.key ||
        (saved.owner !== undefined && saved.owner !== owner)
      )
        return;
      attempted.current.add(slot);
      void submit(saved);
    });
    return () => {
      live = false;
    };
  }, [allowed, intent, needsSignIn, owner, preview?.availability, submit]);
  const start = (options?: SignInOptions, choice?: LaunchRepeatChoice) => {
    if (busy || recoveryBlocked || needsSignIn || state.status === 'checking') return;
    if (state.status === 'authenticated' && !allowed) {
      setError(publicCopy.readOnly);
      return;
    }
    let selected: BrowserIntent;
    try {
      const saved =
        intent?.credentialRecovery === undefined ? readIntent(routePath(route)) : intent;
      selected =
        saved?.credentialRecovery !== undefined
          ? saved.credentialRecovery === 'refused'
            ? {
                ...saved,
                key: crypto.randomUUID(),
                submitted: false,
                wireBody: undefined,
                credentialRecovery: 'retry',
              }
            : saved
          : choice === undefined
            ? ((saved?.owner === undefined || saved.owner === owner ? saved : undefined) ??
              createIntent(route))
            : createIntent(route, choice);
      writeIntent(selected);
    } catch (cause) {
      storageFailure(cause);
      return;
    }
    setIntent(selected);
    if (state.status === 'anonymous') {
      signInRequest.current = { path: selected.path, options };
      void (signInAction.canReconcile ? signInAction.reconcile() : signInAction.run());
    } else {
      attempted.current.add(`${owner}:${selected.key}`);
      void submit(selected);
    }
  };
  return (
    <>
      {preview === undefined ? (
        error === undefined ? (
          <BrandLoading label={publicCopy.loading} />
        ) : (
          <h1>{publicCopy.pageUnavailable}</h1>
        )
      ) : automatic && error === undefined ? (
        <>
          <header className="public-heading">
            <h1>{preview.title}</h1>
          </header>
          <BrandLoading
            label={
              state.status === 'anonymous' || state.status === 'checking'
                ? 'Signing you in'
                : 'Preparing your agent'
            }
          />
        </>
      ) : (
        <Landing
          preview={preview}
          anonymous={state.status === 'anonymous'}
          legalTerms={state.status === 'anonymous' ? state.legalTerms : undefined}
          busy={busy || recoveryBlocked || needsSignIn || state.status === 'checking'}
          onStart={() => start()}
          onRegister={() => start({ screen: 'register' })}
        />
      )}
      <Presence>
        {error === undefined ? null : (
          <div className="public-notice">
            <p className="public-error" role="alert">
              {error}
            </p>
            {conflict !== undefined ? (
              conflict.path === undefined ? null : (
                <a
                  href={conflict.path}
                  onClick={(event) => {
                    if (
                      event.button !== 0 ||
                      event.metaKey ||
                      event.ctrlKey ||
                      event.shiftKey ||
                      event.altKey ||
                      conflict.path === undefined ||
                      conflict.path === routePath(route)
                    )
                      return;
                    event.preventDefault();
                    onNavigate(parseRoute(conflict.path));
                  }}
                >
                  Return to saved request
                </a>
              )
            ) : needsSignIn ? (
              <SandboxCredentialSetup
                returnTo={credentialReturnTo}
                expectedSubject={intent?.owner}
                onChecked={() => {
                  setNeedsSignIn(false);
                  setError(undefined);
                }}
              />
            ) : preview === undefined && previewMissing ? null : (
              <Button
                disabled={busy || recoveryBlocked}
                onClick={() => {
                  if (preview === undefined) {
                    setError(undefined);
                    setRevision((value) => value + 1);
                  } else start();
                }}
              >
                {publicCopy.retry}
              </Button>
            )}
          </div>
        )}
      </Presence>
      <Presence>
        {existing === undefined ? null : (
          <RepeatChoice
            existing={existing}
            busy={busy}
            onChoose={(choice) => start(undefined, choice)}
            onClose={() => setExisting(undefined)}
          />
        )}
      </Presence>
    </>
  );
}

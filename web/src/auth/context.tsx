import { createRequestCancellation } from '@cma/client';
import { useReadAuthorityLifetime } from './useReadAuthorityLifetime';
import { subscribeToPageFocus } from '../data/pageFocus';
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import { flushSync } from 'react-dom';
import type { AuthProvider, AuthState, SignInOptions, User } from './types';
import {
  accountManualRetryCooldownMs,
  accountRetryFloor,
  accountServerRetryAt,
  boundAccountRuntime,
  nextAccountAttempt,
  readCurrentAccount,
  startSilentSignIn,
  watchCurrentAccount,
} from './retryMetadata';
import type { ReadSubscription } from '../data/readScheduler';
import { SignOutConfirmationRequired } from './types';
import { parseRoute, routePath } from '../routing/routes';
import { retainDocumentShareForSignIn } from '../state/documentShare';
import { retainAgentShareForSignIn } from '../resources/agentShareToken';
import { retainPreparationDraftOwner } from '../state/preparationDraftIdentity';
import { releaseNavigationGuard } from '../routing/navigationGuard';
import { retainFatherDraftForSignIn } from '../bots/fatherDraft';
import { handoffGeneration, suspendVerifiedHandoffOwner } from '../state/verifiedHandoff';
import { clearSignedOutTab, retainVerifiedTabOwner } from './tabRecovery';
import {
  consumeConfirmedSignOut,
  isSignOutNotice,
  openSignOutChannel,
  readSignOutNotice,
  SIGN_OUT_NOTICE_KEY,
} from './signOutNotice';

interface AuthContextValue {
  readonly state: AuthState;
  readonly outage: Extract<AuthState, { status: 'error' }> | undefined;
  readonly retryAt: number | undefined;
  readonly sessionReadSignal: AbortSignal;
  readonly explicitlySignedOut: boolean;
  readonly retry: () => void;
  readonly signIn: (returnTo?: string, options?: SignInOptions) => Promise<void>;
  readonly signOut: (confirm?: boolean) => Promise<void>;
}

const AuthContext = createContext<AuthContextValue | null>(null);

const SILENT_SIGN_IN_TIMEOUT_MS = 10000;
const MAX_RETRY_DELAY_MS = 2_147_483_647;

function hasNewSignOut(previous: string | null): boolean {
  const notice = readSignOutNotice();
  return notice !== null && notice !== previous;
}

export function AuthContextProvider({
  provider,
  children,
  onInitialAccount,
}: {
  readonly provider: AuthProvider;
  readonly onInitialAccount?: (user: User, signal: AbortSignal) => void;
  readonly children: ReactNode;
}) {
  const [state, setState] = useState<AuthState>({ status: 'checking' });
  const [explicitlySignedOut, setExplicitlySignedOut] = useState(false);
  const signedOut = useRef(false);
  const signOutPending = useRef(false);
  const signOutConfirmation = useRef<
    { version: number; continueSignOut: () => Promise<() => void> } | undefined
  >(undefined);
  const signOutNotice = useRef<string | null>(null);
  const currentRead = useRef(0);
  const createAccountReadCancellation = useCallback(() => createRequestCancellation(), []);
  const {
    signal: sessionReadSignal,
    allow: allowSessionReads,
    suspend,
    confirm,
    retire,
  } = useReadAuthorityLifetime(createAccountReadCancellation);
  const [outage, setOutage] = useState<Extract<AuthState, { status: 'error' }>>();
  const [retryAt, setRetryAt] = useState<number>();
  const refreshRef = useRef<() => void>(() => {});
  const suspendRecoveryRef = useRef<() => (next?: AuthState) => void>(() => () => {});
  const retry = useCallback(() => refreshRef.current(), []);

  useEffect(() => {
    if (consumeConfirmedSignOut()) clearSignedOutTab();
    // Guards against a resolved promise landing after unmount, which React 19
    // StrictMode makes routine by running effects twice in development.
    let live = true;
    let inFlight: number | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let failures = 0;
    let retryNotBefore = 0;
    let nextManualRetryAt = 0;
    let suspended = false;
    const runtime = boundAccountRuntime(provider);
    let accountWatch: ReadSubscription<AuthState> | undefined;
    let last: AuthState = { status: 'checking' };
    let firstAccount = true;
    let pendingNavigation = false;
    let pendingRefresh = false;
    let leaving: ReturnType<typeof setTimeout> | undefined;
    signOutNotice.current = readSignOutNotice();
    const seenNotices = new Set([signOutNotice.current]);
    const channel = openSignOutChannel();

    const applyRetryFloor = (next: AuthState) => {
      const serverDelay = accountRetryFloor(next);
      retryNotBefore = performance.now() + serverDelay;
      if (runtime && next.status === 'error') setRetryAt(accountServerRetryAt(provider));
      else setRetryAt(serverDelay > 0 ? Date.now() + serverDelay : undefined);
    };
    suspendRecoveryRef.current = () => {
      suspended = true;
      retire();
      accountWatch?.dispose();
      accountWatch = undefined;
      clearTimeout(timer);
      clearTimeout(leaving);
      leaving = undefined;
      retryNotBefore = 0;
      nextManualRetryAt = 0;
      setRetryAt(undefined);
      failures = 0;
      pendingNavigation = false;
      pendingRefresh = false;
      last = { status: 'checking' };
      return (next) => {
        if (next !== undefined) {
          applyRetryFloor(next);
          if (next.status !== 'error') last = next;
        }
        suspended = false;
        if (runtime && !signedOut.current) startWatch();
      };
    };
    const receiveSignOut = (notice: string, synchronous: boolean) => {
      if (seenNotices.has(notice)) return;
      seenNotices.add(notice);
      const invalidate = () => {
        currentRead.current++;
        suspendRecoveryRef.current();
        signedOut.current = true;
        signOutPending.current = false;
        setExplicitlySignedOut(true);
        setOutage(undefined);
        setState({ status: 'anonymous' });
        allowSessionReads(false);
        clearSignedOutTab();
      };
      if (synchronous) flushSync(invalidate);
      else invalidate();
    };
    const observeSignOut = (synchronous = false) => {
      const notice = readSignOutNotice();
      if (notice === null) return;
      signOutNotice.current = notice;
      receiveSignOut(notice, synchronous);
    };
    const storage = (event: StorageEvent) => {
      if (event.key === SIGN_OUT_NOTICE_KEY) observeSignOut(true);
    };
    const broadcast = ({ data }: MessageEvent<unknown>) => {
      observeSignOut(true);
      if (isSignOutNotice(data)) receiveSignOut(data, true);
    };
    const publish = (next: AuthState, mayNavigate: boolean, version: number) => {
      applyRetryFloor(next);
      if (next.status === 'authenticated') {
        if (last.status === 'authenticated' && last.user.id !== next.user.id) retire();
        retainVerifiedTabOwner(next.user.id);
      } else if (next.status === 'anonymous') {
        suspendVerifiedHandoffOwner();
        releaseNavigationGuard();
        // A lapsed session hides the composer until the owner is verified again.
        // Explicit sign-out and a different verified owner clear the saved Agent draft.
        retainPreparationDraftOwner();
      }
      if (next.status !== 'error') last = next;
      if (mayNavigate && next.status === 'anonymous' && startSilentSignIn(provider)) {
        setOutage(undefined);
        setState({ status: 'checking' });
        leaving = setTimeout(() => {
          leaving = undefined;
          if (!live || version !== currentRead.current) return;
          setState(next);
        }, SILENT_SIGN_IN_TIMEOUT_MS);
        return;
      }
      const signal = allowSessionReads(next.status === 'authenticated');
      if (firstAccount && next.status !== 'error' && next.status !== 'checking') {
        firstAccount = false;
        if (next.status === 'authenticated' && signal) onInitialAccount?.(next.user, signal);
      }
      if (
        next.status === 'error' &&
        (next.reason === 'identity_unavailable' || next.reason === 'service_unavailable')
      ) {
        setOutage(next);
        // Retain mounted views and drafts. This is presentation only;
        // every protected operation still requires server authorization.
        setState(last.status === 'authenticated' ? last : next);
        const delay = Math.min(3000 * 2 ** Math.min(failures++, 4), 30000);
        if (!runtime)
          timer = setTimeout(
            () => refresh(mayNavigate),
            Math.min(
              MAX_RETRY_DELAY_MS,
              Math.max(
                delay + Math.floor(Math.random() * 501),
                Math.ceil(retryNotBefore - performance.now()),
              ),
            ),
          );
      } else {
        failures = 0;
        setOutage(undefined);
        setState(next);
      }
    };
    let mayNavigateOnWatch = true;
    const startWatch = () => {
      if (!runtime || accountWatch || suspended || signedOut.current) return;
      const onLifecycle = (foreground: boolean) => {
        if (!live || suspended || signedOut.current) return;
        suspend(nextAccountAttempt(provider), !foreground);
        if (foreground) accountWatch?.refresh('foreground');
      };
      const onAccount = (next: AuthState, attempt?: number) => {
        if (!live || suspended || signedOut.current || leaving !== undefined) return;
        observeSignOut();
        if (signedOut.current) return;
        if (next.status !== 'error' && !confirm(attempt)) {
          accountWatch?.refresh('foreground');
          return;
        }
        if (next.status === 'anonymous') retire();
        const mayNavigate = mayNavigateOnWatch;
        mayNavigateOnWatch = false;
        publish(next, mayNavigate, currentRead.current);
      };
      accountWatch = watchCurrentAccount(runtime, provider, onAccount, onLifecycle);
    };
    const refresh = (mayNavigate = false, manual = false) => {
      if (!live) return;
      observeSignOut();
      if (signedOut.current || suspended || leaving !== undefined) return;
      if (runtime) {
        mayNavigateOnWatch ||= mayNavigate;
        if (accountWatch) accountWatch.refresh(manual ? 'user' : 'foreground');
        else startWatch();
        return;
      }
      if (manual && (inFlight !== undefined || performance.now() < nextManualRetryAt)) return;
      if (inFlight !== undefined) {
        pendingRefresh = true;
        return;
      }
      clearTimeout(timer);
      const remaining = retryNotBefore - performance.now();
      if (remaining > 0) {
        timer = setTimeout(
          () => refresh(mayNavigate),
          Math.min(MAX_RETRY_DELAY_MS, Math.ceil(remaining)),
        );
        return;
      }
      allowSessionReads(false);
      const version = ++currentRead.current;
      inFlight = version;
      let canFollowUp = false;
      void provider
        .current()
        .then((next) => {
          if (live) observeSignOut();
          if (live && version === currentRead.current) {
            canFollowUp = next.status === 'authenticated' || next.status === 'anonymous';
            publish(next, mayNavigate, version);
          }
        })
        .catch((error: unknown) => {
          // The contract says implementations must not throw, but a provider is
          // injected and may misbehave. Surface it rather than hanging on
          // 'checking' forever, which would render an empty page with no reason.
          if (live && version === currentRead.current) {
            setState({
              status: 'error',
              message: error instanceof Error ? error.message : 'Could not verify your identity.',
            });
          }
        })
        .finally(() => {
          if (inFlight !== version) return;
          inFlight = undefined;
          if (manual) nextManualRetryAt = performance.now() + accountManualRetryCooldownMs;
          const followUp = pendingNavigation || (pendingRefresh && canFollowUp);
          const navigate = pendingNavigation;
          pendingNavigation = false;
          pendingRefresh = false;
          if (live && version === currentRead.current && followUp) refresh(navigate);
        });
    };
    const backgroundRefresh = () => refresh();
    refreshRef.current = () => refresh(false, true);
    const navigation = () => {
      observeSignOut(true);
      if (last.status !== 'anonymous') return;
      if (inFlight !== undefined) {
        pendingNavigation = true;
        return;
      }
      refresh(true);
    };
    const visible = () => {
      if (document.visibilityState !== 'hidden') {
        observeSignOut(true);
        refresh();
      }
    };
    const hideCachedPage = (event: PageTransitionEvent) => {
      if (!event.persisted || signedOut.current || signOutPending.current) return;
      flushSync(() => {
        if (!suspended) currentRead.current++;
        inFlight = undefined;
        clearTimeout(timer);
        clearTimeout(leaving);
        leaving = undefined;
        pendingRefresh = false;
        pendingNavigation = false;
        last = { status: 'checking' };
        suspend(nextAccountAttempt(provider), true);
        setOutage(undefined);
        setState(last);
      });
    };
    const restore = (event: PageTransitionEvent) => {
      observeSignOut(true);
      if (event.persisted && !signedOut.current) {
        hideCachedPage(event);
        if (accountWatch) accountWatch.refresh('foreground');
        else refresh();
      }
    };
    channel?.addEventListener('message', broadcast);
    window.addEventListener('storage', storage);
    window.addEventListener('pagehide', hideCachedPage);
    window.addEventListener('pageshow', restore);
    refresh(true);
    window.addEventListener('popstate', navigation);
    window.addEventListener('cma:navigate', navigation);
    if (!runtime) window.addEventListener('online', backgroundRefresh);
    const unsubscribeVisibility = runtime ? undefined : subscribeToPageFocus(visible);

    return () => {
      live = false;
      currentRead.current += 1;
      retire();
      clearTimeout(timer);
      clearTimeout(leaving);
      refreshRef.current = () => {};
      suspendRecoveryRef.current = () => () => {};
      channel?.close();
      window.removeEventListener('storage', storage);
      window.removeEventListener('pagehide', hideCachedPage);
      window.removeEventListener('pageshow', restore);
      window.removeEventListener('popstate', navigation);
      window.removeEventListener('cma:navigate', navigation);
      if (!runtime) window.removeEventListener('online', backgroundRefresh);
      accountWatch?.dispose();
      unsubscribeVisibility?.();
    };
  }, [provider, allowSessionReads, suspend, confirm, retire, onInitialAccount]);

  const signInGeneration = handoffGeneration();
  const signIn = useCallback(
    async (returnTo?: string, options?: SignInOptions) => {
      const resume = suspendRecoveryRef.current();
      const version = ++currentRead.current;
      allowSessionReads(false);
      let next: AuthState | undefined;
      try {
        const current = parseRoute(window.location.pathname);
        if (current.kind === 'agent_share') {
          retainAgentShareForSignIn(current.shareId, signInGeneration);
          returnTo = routePath(current);
        }
        if (current.kind === 'document') {
          retainDocumentShareForSignIn(current.documentId, signInGeneration);
          returnTo = routePath(current);
        }
        if (state.status === 'anonymous' && current.kind === 'bot_new') {
          retainFatherDraftForSignIn(signInGeneration);
          returnTo = routePath(current);
        }
        await provider.signIn(returnTo, options);
        if (version !== currentRead.current || hasNewSignOut(signOutNotice.current)) return;
        next = await readCurrentAccount(provider);
        if (version !== currentRead.current || hasNewSignOut(signOutNotice.current)) return;
        if (next.status === 'authenticated') {
          signedOut.current = false;
          setExplicitlySignedOut(false);
          retainVerifiedTabOwner(next.user.id);
        } else if (next.status === 'anonymous') {
          suspendVerifiedHandoffOwner();
          retainPreparationDraftOwner();
        }
        allowSessionReads(next.status === 'authenticated');
        setOutage(undefined);
        setState(next);
      } catch (error: unknown) {
        if (version !== currentRead.current) return;
        setState({
          status: 'error',
          message: error instanceof Error ? error.message : 'Sign-in could not be started.',
        });
      } finally {
        if (version === currentRead.current) resume(next);
      }
    },
    [provider, allowSessionReads, signInGeneration, state.status],
  );

  const signOut = useCallback(
    async (confirm = false) => {
      const continuation = signOutConfirmation.current;
      if (confirm && continuation?.version !== currentRead.current) return;
      signOutConfirmation.current = undefined;
      const resume = suspendRecoveryRef.current();
      const version = ++currentRead.current;
      signOutPending.current = true;
      flushSync(() => {
        releaseNavigationGuard();
        allowSessionReads(false);
        setOutage(undefined);
        setState({ status: 'checking' });
      });
      try {
        const complete =
          confirm && continuation ? await continuation.continueSignOut() : await provider.signOut();
        if (version !== currentRead.current) return;
        // A failed or ambiguous logout must retain the owner's recovery records.
        // Confirmed logout clears them before the provider can leave this page.
        clearSignedOutTab();
        complete?.();
        signOutNotice.current = readSignOutNotice();
        signedOut.current = true;
        signOutPending.current = false;
        setExplicitlySignedOut(true);
        const next = { status: 'anonymous' } as const;
        setState(next);
        resume(next);
      } catch (error) {
        if (version !== currentRead.current) return;
        const canContinueSignOut = !confirm && error instanceof SignOutConfirmationRequired;
        if (canContinueSignOut) {
          signOutConfirmation.current = { version, continueSignOut: error.continueSignOut };
        }
        // Keep background identity checks suspended so reconnect cannot replace
        // the retry while sign-out is still unconfirmed.
        setState({
          status: 'error',
          reason: 'sign_out_failed',
          canContinueSignOut,
          message: 'Your session may still be active. Try signing out again.',
        });
      }
    },
    [provider, allowSessionReads],
  );

  const value = useMemo<AuthContextValue>(
    () => ({
      state,
      outage,
      retryAt,
      sessionReadSignal,
      explicitlySignedOut,
      retry,
      signIn,
      signOut,
    }),
    [state, outage, retryAt, sessionReadSignal, explicitlySignedOut, retry, signIn, signOut],
  );

  return <AuthContext value={value}>{children}</AuthContext>;
}

export function useAuth(): AuthContextValue {
  const value = useContext(AuthContext);
  if (value === null) throw new Error('useAuth must be used within an AuthContextProvider');
  return value;
}

export function useSignIn() {
  return useContext(AuthContext)?.signIn;
}

export function useIdentityUncertain(): boolean {
  const value = useContext(AuthContext);
  return value !== null && (value.outage !== undefined || value.state.status !== 'authenticated');
}

/** Account identity for optional owner controls; absent outside an authenticated shell. */
export function useAuthenticatedSubject(): string | undefined {
  const value = useContext(AuthContext);
  return value?.state.status === 'authenticated' ? value.state.user.id : undefined;
}

/** The server supplies the provider link only to a verified personal account. */
export function useModelCreditsManagementUrl(): string | undefined {
  const value = useContext(AuthContext);
  return value?.state.status === 'authenticated' && value.outage === undefined
    ? value.state.user.modelCreditsManagementUrl
    : undefined;
}

/** Access to background reads backed by the current same-origin session. */
export function useSessionReadSignal(): AbortSignal | undefined {
  return useContext(AuthContext)?.sessionReadSignal;
}

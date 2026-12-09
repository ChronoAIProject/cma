import { AsyncStatus } from '../ui/AsyncStatus';
import { Presence } from '../ui/Presence';
import { useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react';
import { AgentMascot, useBrandTheme } from '../brand/AgentMascot';
import { landingMascotAssets } from '../assets/brand/pixel/landing/assets';
import { pixelBrand } from '../assets/brand/pixel/identity';
import { useAppearanceSelection } from '../theme/appearance';
import { Button } from '../ui/Button';
import { LegalNotice, LegalDocumentLink } from '../auth/LegalNotice';
import type { LegalTerms } from '../auth/types';
import '../styles/landing-palette.css';
import './SignInLanding.css';

const HOW_SECTION_ID = 'how';
const LEGACY_HOW_HREF = '#sign-in-landing-how';
const HOW_HREF = `#${HOW_SECTION_ID}`;
const LANDING_PLAYBACK_SCOPE = {};
const REDUCED_MOTION_QUERY = '(prefers-reduced-motion: reduce)';

const STEPS = [
  {
    title: 'Give an Agent a task',
    action: 'idea',
    body: 'Start with a question or an idea. Add a GitHub repository or files if you need them.',
  },
  {
    title: 'Work in the browser',
    action: 'working',
    body: 'Guide your Agent in a private cloud workspace with your files and conversation together.',
  },
  {
    title: 'Review and return',
    action: 'love',
    body: 'Review what changed and pick up where you left off when you come back.',
  },
] as const;

type LandingTheme = 'light' | 'dark';

function LandingHeader({
  theme,
  mainId,
  onThemeChange,
}: {
  readonly theme: LandingTheme;
  readonly mainId: string;
  readonly onThemeChange: (theme: LandingTheme) => void;
}) {
  const next = theme === 'dark' ? 'light' : 'dark';
  return (
    <header className="sign-in-landing__header">
      <div className="sign-in-landing__header-inner">
        <div className="sign-in-landing__identity">
          <a href="/" aria-label="CMA home">
            <img
              className="sign-in-landing__wordmark"
              src={pixelBrand.landingLockup[theme]}
              width={pixelBrand.landingLockup.width}
              height={pixelBrand.landingLockup.height}
              alt="CMA"
            />
          </a>
          <span className="sign-in-landing__product">ChronoAI Managed Agent</span>
        </div>
        <a className="sign-in-landing__skip sr-only" href={`#${mainId}`}>
          Skip to main content
        </a>
        <nav className="sign-in-landing__nav" aria-label="Landing">
          <a href={HOW_HREF}>How it works</a>
          <Button
            variant="outline"
            placement="sign-in-landing__theme"
            aria-label={`Switch to ${next} theme`}
            onClick={() => onThemeChange(next)}
          >
            <svg
              aria-hidden="true"
              viewBox="0 0 9 9"
              fill="currentColor"
              shapeRendering="crispEdges"
            >
              <path
                d={
                  theme === 'light'
                    ? 'M3 3h3v3H3zM4 0h1v1H4zM4 8h1v1H4zM0 4h1v1H0zM8 4h1v1H8zM1 1h1v1H1zM7 1h1v1H7zM1 7h1v1H1zM7 7h1v1H7z'
                    : 'M3 1h3v1H3zM2 2h2v1H2zM1 3h2v2H1zM1 5h3v1H1zM7 5h1v1H7zM2 6h6v1H2zM3 7h4v1H3z'
                }
              />
            </svg>
          </Button>
        </nav>
      </div>
    </header>
  );
}

const compactTitleQuery = '(max-width: 640px)';

function subscribeTitleSize(notify: () => void) {
  const query = window.matchMedia?.(compactTitleQuery);
  query?.addEventListener('change', notify);
  return () => query?.removeEventListener('change', notify);
}

function titleSize() {
  return window.matchMedia?.(compactTitleQuery).matches ? 128 : 192;
}

function TitleMascot({
  theme,
  playing,
}: {
  readonly theme: LandingTheme;
  readonly playing: boolean;
}) {
  const size = useSyncExternalStore(subscribeTitleSize, titleSize);
  return (
    <div className="sign-in-landing__brand">
      <span className="sign-in-landing__sprite">
        <AgentMascot
          visual={{ action: 'ready', label: 'Ready' }}
          size={size}
          artwork={landingMascotAssets.ready}
          appearance={theme}
          decorative
          playback={{ scope: LANDING_PLAYBACK_SCOPE, enabled: playing, clock: 'continuous' }}
        />
      </span>
    </div>
  );
}

function StageArt({
  stage,
  step,
  theme,
  playing,
}: {
  readonly stage: number;
  readonly theme: LandingTheme;
  readonly playing: boolean;
  readonly step: (typeof STEPS)[number];
}) {
  return (
    <div className="sign-in-landing__step-art">
      <span className="sign-in-landing__stage">Stage 0{stage}</span>
      <span className="sign-in-landing__pips" aria-hidden="true">
        {STEPS.map(({ action }, index) => (
          <span key={action} data-filled={index < stage || undefined} />
        ))}
      </span>
      <span className="sign-in-landing__sprite">
        <AgentMascot
          visual={{ action: step.action, label: step.title }}
          size={128}
          artwork={landingMascotAssets[step.action]}
          appearance={theme}
          decorative
          playback={{ scope: LANDING_PLAYBACK_SCOPE, enabled: playing, clock: 'continuous' }}
        />
      </span>
    </div>
  );
}

export function SignInLanding({
  onSignIn,
  legalTerms,
  destination = 'Agent Manager',
}: {
  readonly onSignIn: () => Promise<void>;
  readonly legalTerms?: LegalTerms;
  readonly destination?: 'Agent Manager' | 'Event Gateway' | 'Consumers';
}) {
  const [playing, setPlaying] = useState(true);
  const [themeOverride, setThemeOverride] = useState<LandingTheme>();
  const selection = useAppearanceSelection();
  const brandTheme = useBrandTheme();
  const theme = themeOverride ?? (selection === 'system' ? brandTheme : (selection ?? 'light'));
  const [phase, setPhase] = useState<'ready' | 'entering' | 'failed'>('ready');
  const busy = phase === 'entering';
  const pending = useRef(false);
  const howHeading = useRef<HTMLHeadingElement>(null);
  const mainId = useId();
  const titleId = useId();
  const signIn = useRef(onSignIn);

  useLayoutEffect(() => {
    // A delayed session check can mount the heading after native fragment scrolling.
    if ([HOW_HREF, LEGACY_HOW_HREF].includes(window.location.hash)) {
      howHeading.current?.scrollIntoView({ block: 'start', behavior: 'instant' });
    }
  }, []);

  useEffect(() => {
    signIn.current = onSignIn;
  }, [onSignIn]);

  function activate() {
    if (pending.current) return;
    pending.current = true;
    setPhase('entering');
  }

  useEffect(() => {
    if (!busy) return;
    const timer = setTimeout(
      () => {
        void signIn.current().catch(() => {
          pending.current = false;
          setPhase('failed');
        });
      },
      window.matchMedia(REDUCED_MOTION_QUERY).matches ? 0 : 200,
    );
    return () => clearTimeout(timer);
  }, [busy]);

  return (
    <div className="sign-in-landing" data-landing-theme={theme}>
      <LandingHeader theme={theme} mainId={mainId} onThemeChange={setThemeOverride} />
      <main className="sign-in-landing__layout" id={mainId} tabIndex={-1}>
        <section className="sign-in-landing__hero" aria-labelledby={titleId}>
          <div className="sign-in-landing__clouds" aria-hidden="true">
            {[
              'M3 0h4v1h2v1h2v1h1v1H0V3h1V2h1V1h1z',
              'M5 0h4v1H5zM3 1h7v1H3zM1 2h10v1H1zM0 3h12v1H0z',
              'M3 0h4v1h2v1h2v1h1v1H0V3h1V2h1V1h1z',
            ].map((path, index) => (
              <svg key={index} viewBox="0 0 12 4" fill="currentColor" shapeRendering="crispEdges">
                <path d={path} />
              </svg>
            ))}
          </div>
          <TitleMascot theme={theme} playing={playing} />
          <Button
            placement="sign-in-landing__motion"
            aria-label={playing ? 'Pause mascot animation' : 'Play mascot animation'}
            onClick={() => setPlaying(!playing)}
            icon={
              <svg viewBox="0 0 16 16" fill="currentColor">
                <path d={playing ? 'M4 3h3v10H4zm5 0h3v10H9z' : 'M5 3l8 5-8 5z'} />
              </svg>
            }
          />
          <div className="sign-in-landing__copy">
            <h1 id={titleId}>Cloud Agents</h1>
            <p>An Agent with its own computer</p>
          </div>
          <div className="sign-in-landing__actions">
            <Button
              variant="primary"
              placement="sign-in-landing__start"
              onClick={activate}
              aria-disabled={busy || undefined}
            >
              Get Started
              <svg
                aria-hidden="true"
                viewBox="0 0 7 7"
                fill="currentColor"
                shapeRendering="crispEdges"
              >
                <path d="M0 3h5v1H0zm3-2h1v1H3zm1 1h1v1H4zm1 1h1v1H5zM4 4h1v1H4zM3 5h1v1H3z" />
              </svg>
            </Button>
            <a className="sign-in-landing__how-link" href={HOW_HREF}>
              See how it works
              <svg
                aria-hidden="true"
                viewBox="0 0 7 7"
                fill="currentColor"
                shapeRendering="crispEdges"
              >
                <path d="M3 0h1v6H3zM1 3h1v1H1zm1 1h1v1H2zm2 0h1v1H4zm1-1h1v1H5z" />
              </svg>
            </a>
          </div>
          <div className="sign-in-landing__notes">
            <p>Sign in with NyxID to open {destination}.</p>
            {legalTerms === undefined ? null : <LegalNotice terms={legalTerms} />}
            <AsyncStatus as="span" live="polite" className="sr-only">
              {busy ? 'Opening NyxID sign-in…' : ''}
            </AsyncStatus>
          </div>
          <Presence>
            {phase === 'failed' ? (
              <div className="sign-in-landing__alert" role="alert">
                <p>Sign-in could not be started.</p>
                <Button variant="outline" size="sm" onClick={activate}>
                  Try again
                </Button>
              </div>
            ) : null}
          </Presence>
        </section>
        <section className="sign-in-landing__section" aria-labelledby={HOW_SECTION_ID}>
          <h2 id={HOW_SECTION_ID} ref={howHeading} tabIndex={-1}>
            How it works
          </h2>
          <ol className="sign-in-landing__grid" role="list">
            {STEPS.map((step, index) => (
              <li key={step.action} className="sign-in-landing__card">
                <StageArt stage={index + 1} step={step} theme={theme} playing={playing} />
                <div className="sign-in-landing__step-copy">
                  <h3>{step.title}</h3>
                  <p>{step.body}</p>
                </div>
              </li>
            ))}
          </ol>
        </section>
      </main>
      <footer className="sign-in-landing__footer">
        <div>
          <span>ChronoAI Managed Agent</span>
          {legalTerms === undefined ? null : (
            <div className="sign-in-landing__legal">
              <LegalDocumentLink kind="terms" terms={legalTerms} />
              <LegalDocumentLink kind="privacy" terms={legalTerms} />
            </div>
          )}
        </div>
      </footer>
    </div>
  );
}

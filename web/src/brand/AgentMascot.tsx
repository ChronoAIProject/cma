import { type Ref, useImperativeHandle, useRef, useState, useSyncExternalStore } from 'react';
import { agentMascotAssets } from './agentMascotAssets';
import type { AgentVisual } from './agentVisual';
import { useMascotFrame, type MascotPlayback } from './useMascotFrame';
import './agent-mascot.css';

export type AgentMascotSize = 16 | 32 | 48 | 96 | 144 | 192;

interface MascotArtwork {
  readonly frameDurationsMs: readonly number[];
  readonly phaseMs: number;
  readonly light: MascotImages;
  readonly dark: MascotImages;
}

interface MascotImages {
  readonly sprite: string;
  readonly poster: string;
}

type AgentMascotProps = {
  readonly visual: Pick<AgentVisual, 'action' | 'label'>;
  readonly ref?: Ref<HTMLSpanElement>;
  readonly playback?: MascotPlayback;
  readonly decorative?: boolean;
  readonly appearance?: 'light' | 'dark';
} & (
  | { readonly size: AgentMascotSize; readonly artwork?: MascotArtwork }
  | { readonly size: 128; readonly artwork: MascotArtwork }
);

function resolvedTheme() {
  return document.body.hasAttribute('data-ds-dark-theme') ? 'dark' : 'light';
}

function subscribeToTheme(notify: () => void) {
  const observer = new MutationObserver(notify);
  observer.observe(document.body, { attributeFilter: ['data-ds-dark-theme'] });
  return () => observer.disconnect();
}

export function useBrandTheme() {
  return useSyncExternalStore(subscribeToTheme, resolvedTheme);
}

function Poster({ src, size }: { readonly src: string; readonly size: number }) {
  const [failed, setFailed] = useState(false);
  return failed ? (
    <span className="agent-mascot__fallback" />
  ) : (
    <img
      className="agent-mascot__poster"
      src={src}
      alt=""
      width={size}
      height={size}
      onError={() => setFailed(true)}
    />
  );
}

function Sprite({
  src,
  poster,
  size,
  frame,
  frames,
}: {
  readonly src: string;
  readonly poster: string;
  readonly size: number;
  readonly frame: number;
  readonly frames: number;
}) {
  const [loaded, setLoaded] = useState(false);
  return (
    <span className="agent-mascot__sprite" style={{ inlineSize: size, blockSize: size }}>
      {loaded ? null : <Poster src={poster} size={size} />}
      <img
        hidden={!loaded}
        src={src}
        alt=""
        width={size * frames}
        height={size}
        onLoad={() => setLoaded(true)}
        onError={() => setLoaded(false)}
        style={{ transform: `translateX(${-frame * size}px)` }}
      />
    </span>
  );
}

export function AgentMascot({
  visual,
  size,
  ref,
  playback,
  decorative,
  artwork,
  appearance,
}: AgentMascotProps) {
  const brandTheme = useBrandTheme();
  const theme = appearance ?? brandTheme;
  const slot = useRef<HTMLSpanElement>(null);
  useImperativeHandle(ref, () => slot.current!, []);
  const motion = agentMascotAssets[visual.action];
  const images = artwork?.[theme] ?? {
    sprite: motion[theme].sprite,
    poster: motion[theme].posters[size === 16 || size === 32 ? size : 48],
  };
  const frameDurations = artwork?.frameDurationsMs ?? motion.frameDurationsMs;
  const frame = useMascotFrame(
    slot,
    artwork ? 'decorative' : visual.action,
    frameDurations,
    playback,
    artwork?.phaseMs,
  );
  const slotSize = size === 16 ? 24 : size;

  return (
    <span className="agent-mascot" data-testid="agent-mascot">
      <span
        ref={slot}
        className="agent-mascot__artwork"
        style={{ inlineSize: slotSize, blockSize: slotSize }}
        aria-hidden="true"
      >
        {frame === undefined ? (
          <Poster key={images.poster} src={images.poster} size={size} />
        ) : (
          <Sprite
            key={images.sprite}
            src={images.sprite}
            poster={images.poster}
            size={size}
            frame={frame}
            frames={frameDurations.length}
          />
        )}
      </span>
      {decorative ? null : <span>{visual.label}</span>}
    </span>
  );
}

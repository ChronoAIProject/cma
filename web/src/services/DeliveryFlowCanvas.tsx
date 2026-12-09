import {
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type RefObject,
  type ReactNode,
} from 'react';
import { flushSync } from 'react-dom';
import {
  Background,
  Controls,
  Handle,
  Position,
  MarkerType,
  ReactFlow,
  useReactFlow,
  type FitViewOptions,
  type Node,
  type NodeProps,
  type Edge,
} from '@xyflow/react';
import { ChannelNodeIcon } from './ChannelNodeIcon';
import type { ChannelNode, ChannelSelection } from './channelTopology';
import '@xyflow/react/dist/style.css';

type CardData = Record<string, unknown> & {
  value: ChannelNode;
  selected: boolean;
  stacked: boolean;
  inspectorId?: string;
  onSelect?: (selection: ChannelSelection) => void;
};
type CardNode = Node<CardData, 'delivery'>;
function MapNode({ data }: { data: CardData }) {
  const { value } = data;
  const label = `${value.key === 'toolsets' ? 'Toolsets' : value.selection.kind === 'producer' ? 'Producer' : value.selection.kind === 'consumer' ? 'Consumer' : 'Channel'}: ${value.title}, ${value.subtitle}, ${value.detail}`;
  const content = (
    <>
      <span className="channel-map__icon" aria-hidden="true" data-identity={value.identity}>
        <ChannelNodeIcon node={value} />
      </span>
      <span className="channel-map__text">
        <strong title={value.title}>{value.title}</strong>{' '}
        <span title={value.subtitle}>{value.subtitle}</span>{' '}
        <small title={value.detail} data-pending={value.pending || undefined}>
          {value.detail}
        </small>
      </span>
    </>
  );
  return data.onSelect ? (
    <button
      type="button"
      className="channel-map__node nodrag nopan"
      aria-label={label}
      aria-pressed={data.selected}
      aria-controls={data.inspectorId}
      data-kind={value.selection.kind}
      onClick={(event) => {
        event.stopPropagation();
        data.onSelect?.(value.selection);
      }}
    >
      {content}
    </button>
  ) : (
    <div
      className="channel-map__node channel-map__node--illustration"
      data-kind={value.selection.kind}
    >
      {content}
    </div>
  );
}
function Card({ data }: NodeProps<CardNode>) {
  const { value, stacked } = data;
  return (
    <>
      {value.selection.kind !== 'producer' && value.key !== 'toolsets' && (
        <Handle type="target" position={stacked ? Position.Top : Position.Left} />
      )}
      <MapNode data={data} />
      {value.selection.kind !== 'consumer' && (
        <Handle type="source" position={stacked ? Position.Bottom : Position.Right} />
      )}
    </>
  );
}
const nodeTypes = { delivery: Card };
const motion = '(prefers-reduced-motion: reduce)';
const stackedViewport = '(max-width: 900px)';
const subscribeMedia = (media: string) => (notify: () => void) => {
  const query = window.matchMedia(media);
  query.addEventListener('change', notify);
  return () => query.removeEventListener('change', notify);
};

const subscribeMotion = subscribeMedia(motion);
const subscribeStacked = subscribeMedia(stackedViewport);

export function DeliveryFlowCanvas(props: Parameters<typeof Flow>[0]) {
  const stacked = useSyncExternalStore(
    subscribeStacked,
    () => window.matchMedia(stackedViewport).matches,
    () => false,
  );
  if (!stacked || props.illustrative) return <Flow {...props} />;
  const { groups, toolsets, overlay, selected, onSelect, inspectorId } = props;
  function renderNode(value: ChannelNode) {
    return (
      <MapNode
        key={value.key}
        data={{ value, selected: value.key === selected, stacked, onSelect, inspectorId }}
      />
    );
  }
  return (
    <div className="studio-map-stack">
      <div className="studio-map-stack__actions">{overlay}</div>
      {groups.map((group, index) => (
        <section key={index} aria-label={['Sources', 'Routing', 'Agents'][index]}>
          <h3>{['Sources', 'Routing', 'Agents'][index]}</h3>
          {group.map(renderNode)}
          {index === 0 && group.length === 0 && <p>No sources configured</p>}
        </section>
      ))}
      {toolsets && (
        <section aria-label="Event tools">
          <h3>Event tools</h3>
          {renderNode(toolsets)}
        </section>
      )}
    </div>
  );
}

function Flow({
  groups,
  toolsets,
  overlay,
  selected,
  onSelect,
  inspectorId,
  illustrative = false,
}: {
  readonly groups: readonly (readonly ChannelNode[])[];
  readonly toolsets?: ChannelNode;
  readonly overlay?: ReactNode;
  readonly selected?: string;
  readonly onSelect?: (selection: ChannelSelection) => void;
  readonly inspectorId?: string;
  readonly illustrative?: boolean;
}) {
  const container = useRef<HTMLDivElement>(null);
  const [stacked, setStacked] = useState(false);
  useEffect(() => {
    const element = container.current;
    if (!element) return;
    let frame: number | undefined;
    let currentStacked = false;
    const observer = new ResizeObserver(() => {
      const nextStacked = element.clientWidth < 640;
      if (frame !== undefined || nextStacked === currentStacked) return;
      frame = requestAnimationFrame(() => {
        frame = undefined;
        currentStacked = element.clientWidth < 640;
        // Commit before delivery so React Flow cannot flush a pending layout
        // change while processing its own observer notifications.
        flushSync(() => setStacked(currentStacked));
      });
    });
    observer.observe(element);
    return () => {
      observer.disconnect();
      if (frame !== undefined) cancelAnimationFrame(frame);
    };
  }, []);
  const overlayElement = useRef<HTMLDivElement>(null);
  const [overlayHeight, setOverlayHeight] = useState(0);
  const hasOverlay = overlay !== undefined;
  useLayoutEffect(() => {
    const element = overlayElement.current;
    if (!element) return;
    let frame: number | undefined;
    const measure = () => setOverlayHeight(element.clientHeight);
    measure();
    const observer = new ResizeObserver(() => {
      if (frame !== undefined) return;
      // The overlay height sizes its observed map ancestor. Resize it after this delivery.
      frame = requestAnimationFrame(() => {
        frame = undefined;
        flushSync(measure);
      });
    });
    observer.observe(element);
    return () => {
      observer.disconnect();
      if (frame !== undefined) cancelAnimationFrame(frame);
    };
  }, [hasOverlay]);
  // React Flow can use these options while a resize fit is queued.
  const automaticFitOptions = useMemo(
    () =>
      ({
        padding: {
          top: `${overlayHeight + 48}px`,
          bottom: '64px',
          left: '32px',
          right: '32px',
        },
        maxZoom: 1,
      }) satisfies FitViewOptions,
    [overlayHeight],
  );
  const reduced = useSyncExternalStore(
    subscribeMotion,
    () => window.matchMedia(motion).matches,
    () => false,
  );
  const nodes = useMemo<CardNode[]>(
    () => [
      ...groups.flatMap((group, column) =>
        group.map((value, row) => ({
          id: value.key,
          type: 'delivery' as const,
          position: stacked
            ? {
                x: 0,
                y:
                  (groups.slice(0, column).reduce((total, values) => total + values.length, 0) +
                    row +
                    (toolsets && column > 1 ? 1 : 0)) *
                  120,
              }
            : { x: column * 360, y: (row - (group.length - 1) / 2) * 120 },
          width: 240,
          height: 88,
          data: { value, stacked, selected: value.key === selected, onSelect, inspectorId },
        })),
      ),
      ...(toolsets
        ? [
            {
              id: toolsets.key,
              type: 'delivery' as const,
              position: stacked
                ? { x: 0, y: ((groups[0]?.length ?? 0) + (groups[1]?.length ?? 0)) * 120 }
                : { x: 360, y: Math.max(180, ((groups[1]?.length ?? 1) - 1) * 60 + 180) },
              width: 240,
              height: 88,
              data: {
                value: toolsets,
                stacked,
                selected: toolsets.key === selected,
                onSelect,
                inspectorId,
              },
            },
          ]
        : []),
    ],
    [groups, toolsets, selected, onSelect, inspectorId, stacked],
  );
  const edges = useMemo<Edge[]>(
    () => [
      ...groups.flatMap((group, column) =>
        column === 0
          ? []
          : (groups[column - 1] ?? []).flatMap((source) =>
              group.map((target) => ({
                id: `${source.key}:${target.key}`,
                source: source.key,
                target: target.key,
                type: 'smoothstep',
                animated: !reduced,
                markerEnd: {
                  type: MarkerType.ArrowClosed,
                  color: 'var(--dsw-alias-label-tertiary)',
                  width: 16,
                  height: 16,
                },
              })),
            ),
      ),
      ...(toolsets
        ? (groups[2] ?? [])
            .filter((target) => !target.pending)
            .map((target) => ({
              id: `${toolsets.key}:${target.key}`,
              source: toolsets.key,
              target: target.key,
              type: 'smoothstep',
              className: 'delivery-flow__tool-catalog',
              label: 'Tools',
              animated: false,
            }))
        : []),
    ],
    [groups, toolsets, reduced],
  );
  return (
    <div
      ref={container}
      className="delivery-flow"
      data-illustrative={illustrative || undefined}
      style={
        stacked && !illustrative
          ? { minHeight: overlayHeight + nodes.length * 120 + 120 }
          : undefined
      }
    >
      <ReactFlow
        aria-label="Delivery map"
        aria-hidden={illustrative || undefined}
        inert={illustrative || undefined}
        proOptions={illustrative ? { hideAttribution: true } : undefined}
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        fitView
        fitViewOptions={automaticFitOptions}
        minZoom={0.35}
        maxZoom={1.4}
        nodesDraggable={false}
        nodesConnectable={false}
        nodesFocusable={false}
        edgesFocusable={false}
        elementsSelectable={false}
        onNodeClick={onSelect ? (_event, node) => onSelect(node.data.value.selection) : undefined}
        panOnDrag={!illustrative}
        zoomOnScroll={!illustrative}
        zoomOnPinch={!illustrative}
        zoomOnDoubleClick={false}
        preventScrolling={!illustrative}
        ariaLabelConfig={{
          // The library renders an unlabelable wrapper around already named buttons.
          'controls.ariaLabel': undefined,
          'controls.zoomIn.ariaLabel': 'Zoom in delivery map',
          'controls.zoomOut.ariaLabel': 'Zoom out delivery map',
          'controls.fitView.ariaLabel': 'Fit delivery map',
        }}
      >
        <ViewportFit container={container} reduced={reduced} options={automaticFitOptions} />
        <Background gap={24} size={1} />
        {!illustrative ? (
          <Controls
            showInteractive={false}
            fitViewOptions={{ padding: automaticFitOptions.padding }}
          />
        ) : null}
      </ReactFlow>
      {/* The static figure provides the text alternative. Keep the credit reachable outside its inert canvas. */}
      {illustrative ? (
        <div className="react-flow__panel bottom right react-flow__attribution">
          <a
            href="https://reactflow.dev"
            target="_blank"
            rel="noopener noreferrer"
            aria-label="React Flow attribution"
          >
            React Flow
          </a>
        </div>
      ) : null}
      {overlay ? (
        <div ref={overlayElement} className="delivery-flow__overlay">
          {overlay}
        </div>
      ) : null}
    </div>
  );
}

function ViewportFit({
  container,
  reduced,
  options,
}: {
  readonly container: RefObject<HTMLDivElement | null>;
  readonly reduced: boolean;
  readonly options: FitViewOptions;
}) {
  const { fitView } = useReactFlow();
  const frame = useRef<number | null>(null);
  const fit = useEffectEvent(() => {
    frame.current = null;
    const element = container.current;
    if (element && element.clientWidth > 0)
      void fitView({ ...options, duration: reduced ? 0 : 200 });
  });
  const scheduleFit = useEffectEvent(() => {
    if (frame.current !== null) cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(() => fit());
  });
  useEffect(() => {
    const element = container.current;
    if (!element) return;
    const observer = new ResizeObserver(() => scheduleFit());
    observer.observe(element);
    return () => {
      if (frame.current !== null) cancelAnimationFrame(frame.current);
      frame.current = null;
      observer.disconnect();
    };
  }, [container]);
  useEffect(() => {
    scheduleFit();
  }, [options, reduced, fitView]);
  return null;
}

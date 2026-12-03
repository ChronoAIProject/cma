import { useEffect, useState, type ReactElement } from 'react';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { MeasuredChart } from './MeasuredChart';

export type UsageChartLibrary = typeof import('./usageChartLibrary');

let library: UsageChartLibrary | undefined;
let load: Promise<UsageChartLibrary> | undefined;

function loadLibrary() {
  return (load ??= import('./usageChartLibrary').then((module) => {
    library = module;
    return module;
  }));
}

export function UsageChart({
  className,
  children,
}: {
  readonly className: string;
  readonly children: (
    library: UsageChartLibrary,
  ) => ReactElement<{ width?: number; height?: number }>;
}) {
  const [chart, setChart] = useState(library);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    if (chart) return;
    let active = true;
    // Report reads and accessible tables can finish without evaluating the chart library.
    void loadLibrary().then(
      (module) => {
        if (active) setChart(module);
      },
      () => {
        if (active) setFailed(true);
      },
    );
    return () => {
      active = false;
    };
  }, [chart]);
  if (chart) return <MeasuredChart className={className}>{children(chart)}</MeasuredChart>;
  return (
    <div className={className}>
      {failed && <AsyncStatus live="polite">Chart unavailable. Reload to try again.</AsyncStatus>}
    </div>
  );
}

import type { useAgentAccess } from '../../resources/agentAccess';
import type { FileSaveAvailability } from '../../data/agentFiles/save';
import type { useAgentEnvironment } from '../environment/availability';

export function filePanelSaveAccess({
  access,
  accessChecking,
  environment,
  reportsEnvironment,
  lifecycleHeld,
  previousWritablePolicy,
  sandboxChecking,
  shared,
}: {
  readonly access: ReturnType<typeof useAgentAccess>;
  readonly accessChecking: boolean;
  readonly environment: ReturnType<typeof useAgentEnvironment>;
  readonly reportsEnvironment: boolean;
  readonly lifecycleHeld: boolean;
  readonly previousWritablePolicy: number | undefined;
  readonly sandboxChecking: boolean;
  readonly shared: boolean;
}) {
  const authorized = access.state.status === 'ready' ? access.state.value.access : undefined;
  const environmentReady = environment.state.status === 'ready';
  const features = environment.state.status === 'ready' ? environment.state.value : undefined;
  const recheckingEnvironment =
    environment.state.status === 'loading' ||
    (environment.state.status === 'error' && environment.state.transient === true);
  const filesFeature = features?.files;
  const fileAccessWithdrawn =
    filesFeature !== undefined &&
    filesFeature.state !== 'available' &&
    filesFeature.state !== 'temporarily_unavailable';
  const checkingFileWrites =
    filesFeature?.state === 'temporarily_unavailable' ||
    (filesFeature?.state === 'available' &&
      (!filesFeature.writable || filesFeature.reason === 'runtime_not_ready'));
  const mayWrite =
    !checkingFileWrites &&
    (!shared || authorized?.capabilities.includes('operate_agent') === true) &&
    (filesFeature?.writable ?? (!reportsEnvironment || environmentReady));
  const checkingSandbox = accessChecking || sandboxChecking;
  const writeGrantWithdrawn =
    (shared &&
      access.state.status === 'ready' &&
      !authorized?.capabilities.includes('operate_agent')) ||
    (features?.files.state === 'available' &&
      !features.files.writable &&
      previousWritablePolicy !== undefined &&
      features.policy_revision > previousWritablePolicy);
  const saveAccessWithdrawn =
    (lifecycleHeld && !checkingSandbox) ||
    (shared &&
      access.state.status === 'ready' &&
      !authorized?.capabilities.includes('view_files')) ||
    fileAccessWithdrawn ||
    (environment.state.status === 'error' && !environment.state.transient);
  const saveAvailability: FileSaveAvailability = saveAccessWithdrawn
    ? 'withdrawn'
    : checkingSandbox ||
        (!!reportsEnvironment && recheckingEnvironment) ||
        filesFeature?.state === 'temporarily_unavailable' ||
        filesFeature?.reason === 'runtime_not_ready'
      ? 'checking'
      : writeGrantWithdrawn
        ? 'write-withdrawn'
        : 'available';
  return { mayWrite, saveAccessWithdrawn, saveAvailability };
}

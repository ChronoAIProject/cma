import { useProfileViewsClient } from '../api/context';
import { usePickerServices } from '../data/profiles/pickers';
import { environmentName, environmentPublicUrl, optionalTool } from './environmentDisplay';

export function useToolCatalogue(enabled: boolean) {
  const authoring = useProfileViewsClient()?.authoring;
  const source = enabled ? authoring : undefined;
  const { data, listing } = usePickerServices(source, 'requestable');
  const { data: legacy } = usePickerServices(
    listing?.kind === 'complete' || listing?.kind === 'unavailable' ? source : undefined,
  );
  return (id: string) => {
    if (!optionalTool(id)) return { name: 'Tool unavailable', href: undefined };
    const requestable = data?.find((entry) => entry.id === id);
    const tool = legacy?.find((entry) => entry.id === id) ?? requestable;
    return {
      name: environmentName(
        requestable?.name,
        '',
        environmentName(tool?.name, '', 'Tool unavailable'),
      ),
      href: tool?.catalogId ? environmentPublicUrl(tool.detailUrl) : undefined,
    };
  };
}

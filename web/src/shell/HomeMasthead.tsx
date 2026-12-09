import { pixelBrand } from '../assets/brand/pixel/identity';
import { useBrandTheme } from '../brand/AgentMascot';
import { ThemeButton } from '../theme/ThemeButton';

export function HomeMasthead() {
  const appearance = useBrandTheme();
  return (
    <>
      <span className="frame__title frame__title--home">
        <img src={pixelBrand.mark[appearance]} alt="" width={24} height={24} />
        New agent
      </span>
      <ThemeButton placement="frame__theme" />
    </>
  );
}

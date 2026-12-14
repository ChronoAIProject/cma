import styles from './catalogue.module.css';
import * as icons from '../ui/icons';
import * as glyphs from '../ui/glyphs';
import type { Example } from './example';

export const iconExamples: readonly Example[] = [
  {
    name: 'Icons',
    render: () => (
      <ul className={styles['catalogue-icons']}>
        {Object.entries({ ...icons, ...glyphs })
          .sort(([left], [right]) => left.localeCompare(right, 'en'))
          .map(([name, Icon]) => (
            <li id={name} key={name}>
              <Icon />
              <code>{name}</code>
            </li>
          ))}
      </ul>
    ),
  },
];

const id = /^[A-Za-z_][A-Za-z0-9_.:-]{0,63}$/;
const numberPattern = '[+-]?(?:\\d+(?:\\.\\d*)?|\\.\\d+)(?:[eE][+-]?\\d+)?';
const scalar = new RegExp(`^${numberPattern}$`);
const length = new RegExp(`^(${numberPattern})(px|em|rem|%)?$`);
const numericTokens = new RegExp(numberPattern, 'g');

const enums: Readonly<Record<string, string>> = {
  'fill-rule': 'nonzero evenodd',
  'clip-rule': 'nonzero evenodd',
  'stroke-linecap': 'butt round square',
  'stroke-linejoin': 'miter round bevel',
  'vector-effect': 'none non-scaling-stroke',
  spreadmethod: 'pad reflect repeat',
  'font-style': 'normal italic oblique',
  'text-anchor': 'start middle end',
  'dominant-baseline': 'auto middle central hanging alphabetic text-before-edge text-after-edge',
  lengthadjust: 'spacing spacingAndGlyphs',
};
const units =
  'gradientunits clippathunits maskunits maskcontentunits patternunits patterncontentunits'.split(
    ' ',
  );
const fonts =
  'serif|sans-serif|monospace|system-ui|cursive|fantasy|arial|helvetica|verdana|georgia|times new roman|courier new'.split(
    '|',
  );
const nonnegative = 'r rx ry fr width height stroke-width font-size textlength'.split(' ');
const transformArity: Readonly<Record<string, number[]>> = {
  matrix: [6],
  translate: [1, 2],
  scale: [1, 2],
  rotate: [1, 3],
  skewX: [1],
  skewY: [1],
};

function bounded(value: string, min = -100000, max = 100000) {
  const parsed = Number(value);
  return scalar.test(value) && Number.isFinite(parsed) && parsed >= min && parsed <= max;
}

function numbers(value: string, max = 4096) {
  if (!value.trim() || !/^[0-9eE+.,\s-]+$/.test(value)) return;
  const tokens = value.trim().split(/[\s,]+/);
  if (tokens.length <= max && tokens.every((token) => bounded(token))) return tokens;
}

function validLength(value: string, min = -100000) {
  const match = length.exec(value);
  return !!match && bounded(match[1]!, min);
}

function validColor(value: string) {
  if (/^(currentcolor|transparent)$/i.test(value)) return true;
  if (/^(inherit|initial|unset|revert|revert-layer)$/i.test(value)) return false;
  const lexical =
    /^(?:#[0-9a-f]{3,4}|#[0-9a-f]{6}(?:[0-9a-f]{2})?|[a-z]{1,24}|(?:rgb|rgba|hsl|hsla)\([0-9+.,%/\s-]+\))$/i;
  return lexical.test(value) && CSS.supports('color', value);
}

function validTransform(value: string) {
  const functions = [
    ...value.matchAll(/(matrix|translate|scale|rotate|skewX|skewY)\s*\(([^()]*)\)/g),
  ];
  if (functions.length === 0 || functions.length > 32) return false;
  let end = 0;
  for (const match of functions) {
    if (!/^[\s,]*$/.test(value.slice(end, match.index))) return false;
    const args = numbers(match[2]!, 6);
    if (!args || !transformArity[match[1]!]!.includes(args.length)) return false;
    end = match.index + match[0].length;
  }
  return /^\s*$/.test(value.slice(end));
}

export function isSvgHref(name: string) {
  return name === 'href' || name === 'xlink:href';
}

export function svgReference(name: string, value: string) {
  return isSvgHref(name)
    ? value.startsWith('#') && id.test(value.slice(1))
      ? value.slice(1)
      : undefined
    : /^url\(\s*(['"]?)#([A-Za-z_][A-Za-z0-9_.:-]{0,63})\1\s*\)$/i.exec(value)?.[2];
}

export function validSvgValue(name: string, value: string): boolean {
  if (!value || value.length > (name === 'd' ? 16384 : 4096)) return false;
  // eslint-disable-next-line no-control-regex -- Allow XML whitespace while rejecting the other control characters.
  if (/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f]/.test(value)) return false;
  if (name === 'role') return ['img', 'presentation', 'none'].includes(value);
  if (name === 'id') return id.test(value);
  if (isSvgHref(name)) return !!svgReference(name, value);
  if (['fill', 'stroke', 'clip-path', 'mask'].includes(name)) {
    return (
      value === 'none' ||
      !!svgReference(name, value) ||
      ((name === 'fill' || name === 'stroke') && validColor(value))
    );
  }
  if (name === 'color' || name === 'stop-color') return validColor(value);
  if (['opacity', 'fill-opacity', 'stroke-opacity', 'stop-opacity'].includes(name))
    return bounded(value, 0, 1);
  if (name === 'offset') {
    const percent = value.endsWith('%');
    return bounded(percent ? value.slice(0, -1) : value, 0, percent ? 100 : 1);
  }
  if (['transform', 'gradienttransform', 'patterntransform'].includes(name))
    return validTransform(value);
  if (name === 'viewbox') {
    const values = numbers(value, 4);
    return values?.length === 4 && Number(values[2]) > 0 && Number(values[3]) > 0;
  }
  if (name === 'preserveaspectratio')
    return /^(none|x(?:Min|Mid|Max)Y(?:Min|Mid|Max)(?:\s+(?:meet|slice))?)$/.test(value);
  if (name === 'd') {
    if (!/^[Mm][MmLlHhVvCcSsQqTtAaZz0-9eE+.,\s-]*$/.test(value)) return false;
    const tokens = value.match(numericTokens) ?? [];
    return tokens.length <= 4096 && tokens.every((token) => bounded(token));
  }
  if (name === 'points') {
    const values = numbers(value);
    return !!values && values.length >= 4 && values.length % 2 === 0;
  }
  if (name === 'stroke-dasharray')
    return value === 'none' || numbers(value, 64)?.every((token) => Number(token) >= 0) === true;
  if (name === 'stroke-miterlimit') return bounded(value, 1, 100);
  if (name === 'font-family') {
    const names = value
      .toLowerCase()
      .split(',')
      .map((font) => font.trim().replace(/^(['"])(.*)\1$/, '$2'));
    return names.length <= 8 && names.every((font) => fonts.includes(font));
  }
  if (name === 'font-weight') return /^(normal|bold|[1-9]00)$/.test(value);
  const allowed = units.includes(name) ? 'userSpaceOnUse objectBoundingBox' : enums[name];
  if (allowed) return allowed.split(' ').includes(value);
  if (['x', 'y', 'dx', 'dy'].includes(name) && /[\s,]/.test(value)) {
    const values = value.split(/[\s,]+/);
    return values.length <= 128 && values.every((item) => validLength(item));
  }
  return validLength(value, nonnegative.includes(name) ? 0 : -100000);
}

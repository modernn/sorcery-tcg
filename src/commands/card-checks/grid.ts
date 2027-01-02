import { type JsonValue } from '../../authority/canonical-json.ts';
import { matches } from './generate.ts';

/**
 * Damage written square by square, as one engine operation. The notation describes squares by how they lie to
 * each other. This works those words out on a plane, so it holds no printed pattern itself.
 */
type Json = Readonly<Record<string, JsonValue>>;
type Point = readonly [x: number, y: number];
export type Square = Readonly<{ amount: number; forward: number; side: number }>;

const REACH = 4;
const PLANE: readonly Point[] = Array.from({ length: (2 * REACH + 1) ** 2 }, (_, index) =>
  [index % (2 * REACH + 1) - REACH, Math.floor(index / (2 * REACH + 1)) - REACH]);
const AHEAD: Readonly<Record<string, Point>> = { east: [1, 0], north: [0, 1], south: [0, -1], west: [-1, 0] };
const UNIT = { term: 'unit' };
const LOCATION = { term: 'location' };

const list = (value: JsonValue | undefined): readonly JsonValue[] => Array.isArray(value) ? value : [];
const object = (value: JsonValue | undefined): Json =>
  typeof value === 'object' && value !== null && !Array.isArray(value) ? value as Json : {};
const is = (pattern: JsonValue, value: JsonValue | undefined): boolean => matches(pattern, value, {});
const adjacent = ([x, y]: Point, [a, b]: Point): boolean => Math.abs(x - a) + Math.abs(y - b) <= 1;
const nearby = ([x, y]: Point, [a, b]: Point): boolean => Math.abs(x - a) <= 1 && Math.abs(y - b) <= 1;
const order = (squares: readonly Square[]): readonly Square[] =>
  [...squares].sort((a, b) => a.forward - b.forward || a.side - b.side);

function plain(value: JsonValue | undefined): number | undefined {
  return typeof value === 'number' && Number.isInteger(value) && value > 0 && value <= 20 ? value : undefined;
}

/** Joins the parts, unless two of them would give one square two amounts. */
function join(parts: readonly (readonly Square[])[]): readonly Square[] | undefined {
  const all = parts.flat();
  const places = new Set(all.map(({ forward, side }) => `${forward},${side}`));
  return places.size === all.length && all.length > 0 ? order(all) : undefined;
}

/** Damage at a place and on the squares around it, the same in every direction. */
export function squaresAround(effects: readonly JsonValue[], anchor: string): readonly Square[] | undefined {
  const centre = [{ term: anchor }];
  const parts: Square[][] = [];
  let around = false;
  for (const effect of effects) {
    const found: Record<string, JsonValue> = {};
    if (matches({ op: 'damage', n: '$n', recipients: [{ term: 'at', of: centre }, UNIT] }, effect, found)) {
      const amount = plain(found.n);
      if (amount === undefined) return undefined;
      parts.push([{ amount, forward: 0, side: 0 }]);
      continue;
    }
    if (!matches({
      control: 'foreach', of: '$of', effects: [{ op: 'damage', n: '$n', recipients: [{ term: 'at', of: [{ term: 'it' }] }, UNIT] }],
    }, effect, found)) return undefined;
    const amount = plain(found.n);
    const beside = is([{ term: 'at', of: centre, not: true }, { term: 'adjacent', of: centre }, LOCATION], found.of);
    const corners = is([{ term: 'adjacent', of: centre, not: true }, { term: 'nearby', of: centre }, LOCATION], found.of);
    if (amount === undefined || beside === corners) return undefined;
    around = true;
    parts.push(PLANE.filter((point) => beside
      ? adjacent(point, [0, 0]) && !(point[0] === 0 && point[1] === 0)
      : nearby(point, [0, 0]) && !adjacent(point, [0, 0]))
      .map(([side, forward]) => ({ amount, forward, side })));
  }
  return around ? join(parts) : undefined;
}

type Known = ReadonlyMap<string, readonly Point[]>;

/** The points one selection means, from those already named. */
function selected(terms: JsonValue | undefined, known: Known): readonly Point[] | undefined {
  const tests: ((point: Point) => boolean)[] = [];
  const ref = (value: JsonValue | undefined): readonly Point[] | undefined => {
    const found: Record<string, JsonValue> = {};
    return matches([{ term: 'ref', label: '$label' }], value, found) ? known.get(String(found.label)) : undefined;
  };
  let step = false;
  let near = false;
  for (const term of list(terms)) {
    // Every square of the realm is a site or a void.
    if (is({ anyOf: [{ term: 'site' }, { term: 'void' }] }, term)) continue;
    const found: Record<string, JsonValue> = {};
    if (matches({ term: 'inDirection', dir: '$dir', of: '$of' }, term, found)) {
      const [from, ahead] = [ref(found.of), AHEAD[String(found.dir)]];
      if (!from || !ahead) return undefined;
      step = true;
      tests.push(([x, y]) => from.some(([a, b]) => (x - a) * ahead[0] + (y - b) * ahead[1] > 0));
    } else if (matches({ term: '$near', of: '$of' }, term, found) && (found.near === 'adjacent' || found.near === 'nearby')) {
      const from = ref(found.of);
      const close = found.near === 'adjacent' ? adjacent : nearby;
      if (!from) return undefined;
      near = true;
      // A direction and a distance each measured from many squares could mean different ones.
      if (found.near === 'adjacent' && from.length !== 1) return undefined;
      tests.push((point) => from.some((other) => close(point, other)));
    } else if (matches({ term: 'same', prop: '$prop', as: '$as' }, term, found) && (found.prop === 'column' || found.prop === 'row')) {
      const from = ref(found.as);
      const axis = found.prop === 'column' ? 0 : 1;
      if (from?.length !== 1) return undefined;
      tests.push((point) => point[axis] === from[0]![axis]);
    } else return undefined;
  }
  const points = near ? PLANE.filter((point) => tests.every((test) => test(point))) : [];
  // One step in a direction is one square. More would mean the direction was read too widely.
  return points.length === 0 || (step && points.length !== 1) ? undefined : points;
}

/** Damage on squares ahead of the caster, in a direction the player picks. */
export function squaresAhead(effects: readonly JsonValue[]): readonly Square[] | undefined {
  const [first, choice, ...loops] = effects;
  const found: Record<string, JsonValue> = {};
  if (!matches({
    op: 'select', as: '$origin', recipients: [{ term: 'n', n: 1 }, { term: 'at', of: [{ term: 'caster' }] }, LOCATION],
  }, first, found) || !matches({ control: 'choose', n: 1, modes: '$modes' }, choice, found)) return undefined;
  const origin = String(found.origin);
  const patterns: (readonly Square[])[] = [];
  const directions = new Set<string>();
  for (const mode of list(found.modes)) {
    const known = new Map<string, readonly Point[]>([[origin, [[0, 0]]]]);
    const headings = new Set<string>();
    for (const step of list(mode)) {
      const { as: name, op, recipients, ...rest } = object(step);
      if (op !== 'select' || typeof name !== 'string' || known.has(name) || Object.keys(rest).length > 0) return undefined;
      for (const term of list(recipients)) if (object(term).term === 'inDirection') headings.add(String(object(term).dir));
      const points = selected(recipients, known);
      if (!points) return undefined;
      known.set(name, points);
    }
    const [heading] = headings;
    const ahead = heading === undefined ? undefined : AHEAD[heading];
    if (headings.size !== 1 || !ahead) return undefined;
    directions.add(heading!);
    const parts: Square[][] = [];
    for (const loop of loops) {
      const part: Record<string, JsonValue> = {};
      const it = [{ term: 'it' }];
      if (!matches({
        control: 'foreach', of: [{ term: 'ref', label: '$label' }], effects: [{
          op: 'damage', n: '$n', recipients: [{ term: 'at', of: [
            { term: 'same', prop: 'region', as: [{ term: 'ref', label: origin }] },
            { term: 'same', prop: 'column', as: it }, { term: 'same', prop: 'row', as: it }, LOCATION,
          ] }, UNIT],
        }],
      }, loop, part)) return undefined;
      const [amount, points] = [plain(part.n), known.get(String(part.label))];
      if (amount === undefined || !points) return undefined;
      parts.push(points.map(([x, y]) => ({ amount, forward: x * ahead[0] + y * ahead[1] || 0, side: x * ahead[1] - y * ahead[0] || 0 })));
    }
    const squares = join(parts);
    if (!squares) return undefined;
    patterns.push(squares);
  }
  // The four directions must be the same pattern turned. If not, one of them was written down wrong.
  const same = patterns.every((pattern) => JSON.stringify(pattern) === JSON.stringify(patterns[0]));
  return directions.size === 4 && patterns.length === 4 && same ? patterns[0] : undefined;
}

/** The one square a selection names by steps from the card itself. */
function stepped(terms: JsonValue | undefined): Point | undefined {
  const rest = list(terms).filter((term) => !is({ anyOf: [{ term: 'site' }, { term: 'void' }] }, term));
  const found: Record<string, JsonValue> = {};
  const own = matches([{ term: 'inDirection', dir: '$dir' }, { term: 'adjacent' }], rest, found);
  if (!own && !matches([{ term: 'inDirection', dir: '$dir', of: '$of' }, { term: 'adjacent', of: '$of' }], rest, found)) return undefined;
  const from = own ? [0, 0] as const : stepped(found.of);
  const ahead = AHEAD[String(found.dir)];
  return from && ahead && [from[0] + ahead[0], from[1] + ahead[1]];
}

/**
 * Damage around a card that swings one way, with each of the four ways written out. The way it faces is the only
 * one with nothing behind it.
 */
export function squaresTurned(effects: readonly JsonValue[]): readonly Square[] | undefined {
  const found: Record<string, JsonValue> = {};
  if (!matches([{ control: 'choose', n: 1, modes: '$modes' }], effects as JsonValue[], found)) return undefined;
  const patterns: (readonly Square[])[] = [];
  const headings = new Set<string>();
  for (const mode of list(found.modes)) {
    const hits: { amount: number; at: Point }[] = [];
    for (const effect of list(mode)) {
      const part: Record<string, JsonValue> = {};
      if (!matches({ op: 'damage', n: '$n', recipients: [{ term: 'at', of: '$of' }, { term: 'same', prop: 'region' }, UNIT] }, effect, part)) return undefined;
      const [amount, at] = [plain(part.n), stepped(part.of)];
      if (amount === undefined || !at) return undefined;
      hits.push({ amount, at });
    }
    const facing = Object.entries(AHEAD).map(([name, ahead]) => ({ name, squares: join([hits.map(({ amount, at: [x, y] }) =>
      ({ amount, forward: x * ahead[0] + y * ahead[1] || 0, side: x * ahead[1] - y * ahead[0] || 0 }))]) }))
      .filter(({ squares }) => squares?.every(({ forward }) => forward >= 0));
    if (facing.length !== 1) return undefined;
    headings.add(facing[0]!.name);
    patterns.push(facing[0]!.squares!);
  }
  const same = patterns.every((pattern) => JSON.stringify(pattern) === JSON.stringify(patterns[0]));
  return headings.size === 4 && patterns.length === 4 && same ? patterns[0] : undefined;
}

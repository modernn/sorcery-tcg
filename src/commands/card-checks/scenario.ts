import { z } from 'zod';

/** A scenario is data written from the rules and the card data. Nothing in it comes from running the engine. */
const alias = z.string().regex(/^[a-z][a-z0-9-]{0,31}$/u);
const cell = z.string().regex(/^[A-E][1-4]$/u);
const seat = z.enum(['north', 'south']);
const element = z.enum(['air', 'earth', 'fire', 'water']);

export const moveSchema = z.strictObject({
  act: z.enum(['play', 'activate', 'move', 'attack', 'choose', 'decline', 'end-turn', 'draw']),
  /** The card played, or the unit, site or avatar whose ability is used. */
  card: alias.optional(),
  /** Where the played card enters, or where the mover ends. */
  at: cell.optional(),
  /** Everything the player picks: entity names, cells, regions as "C3:underwater", "zone:atlas", "direction:north". */
  picks: z.array(z.string().min(1).max(64)).max(16).default([]),
});

/** One step of a play. What it refuses is asked just before the step is taken. */
const stepSchema = moveSchema.extend({ refuses: z.array(moveSchema).optional() });

const literal = z.union([z.string(), z.number(), z.boolean(), z.null(), z.array(z.string())]);
export const expectationSchema = z.union([
  z.strictObject({ to: literal }),
  z.strictObject({ by: z.number().int() }),
]);

export const scenarioSchema = z.strictObject({
  version: z.literal(1),
  id: z.string().regex(/^[a-z0-9][a-z0-9./_-]{0,127}$/u),
  pieces: z.array(z.string().min(1)).min(1),
  variant: z.string().min(1),
  provenance: z.strictObject({ author: z.string().min(1), rules: z.array(z.string().min(1)).min(1) }),
  /** The entity name whose definition is the real card under test. */
  subject: alias.optional(),
  /** Supporting cards by entity name. Each name is one physical card. */
  cards: z.record(alias, z.record(z.string(), z.unknown())),
  avatars: z.strictObject({ north: alias.optional(), south: alias.optional() }).default({}),
  /** Sites north controls when the check starts, so also the mana available that turn. */
  mana: z.number().int().min(1).max(12),
  affinity: z.partialRecord(element, z.number().int().min(0).max(12)).default({}),
  realm: z.array(z.strictObject({ name: alias, seat, at: cell })).default([]),
  hand: z.array(alias).default([]),
  /** Cells that must stay without a site, for example where the played site goes. */
  clear: z.array(cell).default([]),
  /** Cells with Rubble on them. Each must be beside a site that north has. */
  rubble: z.array(cell).max(4).default([]),
  offers: z.array(moveSchema).default([]),
  refuses: z.array(moveSchema).default([]),
  when: z.array(stepSchema).default([]),
  /** Every observed change must be listed here; an unlisted change fails the check. */
  then: z.record(z.string(), expectationSchema).default({}),
}).superRefine((value, context) => {
  const known = new Set([...Object.keys(value.cards), ...(value.subject === undefined ? [] : [value.subject])]);
  const placed = [...value.realm.map(({ name }) => name), ...value.hand];
  const issue = (message: string): void => { context.addIssue({ code: 'custom', message }); };
  for (const name of [...placed, ...Object.values(value.avatars).filter((item) => item !== undefined)]) if (!known.has(name)) issue(`unknown entity ${name}`);
  if (new Set(placed).size !== placed.length) issue('each entity is one card and can be placed once');
  if (value.offers.length + value.refuses.length + value.when.length === 0) issue('a scenario must check something');
  if (value.when.length > 0 && Object.keys(value.then).length === 0) issue('a play needs an expected result');
  if (value.when.length === 0 && Object.keys(value.then).length > 0) issue('an expected result needs a play');
});

export type Move = z.output<typeof moveSchema>;
export type Expectation = z.output<typeof expectationSchema>;
export type Scenario = z.output<typeof scenarioSchema>;

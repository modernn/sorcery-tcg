import { z } from 'zod';

import {
  raiseZodValidationError,
  validateRawCardSnapshot,
  type RawCard,
  type RawCardSnapshot,
} from './schemas.ts';

const MAX_OFFICIAL_CARDS = 2_000;
const MAX_SETS_PER_CARD = 50;
const MAX_SUBTYPES_PER_CARD = 100;
const MAX_VARIANTS_PER_SET = 100;
/**
 * Set codes, oldest first, as the 2026-08-27 snapshot dated them; 999 is promotional printings.
 * Changing the order of existing codes changes card IDs. Append a new set at the end.
 */
const SET_ORDER: readonly string[] = ['001', '002', '004', '005', '999', '006', '008'];
const PRINTING_ID_PATTERN = /^[a-z0-9]+(?:[-_][a-z0-9]+)*$/;
const SUBTYPE_PATTERN = /^[A-Za-z][A-Za-z0-9]*(?: [A-Za-z][A-Za-z0-9]*)*$/;

const elementNames = ['Air', 'Earth', 'Fire', 'Water'] as const;
const elementMap = {
  Air: 'air',
  Earth: 'earth',
  Fire: 'fire',
  Water: 'water',
} as const;
const cardTypeMap = {
  Avatar: 'avatar',
  Site: 'site',
  Minion: 'minion',
  Aura: 'aura',
  Artifact: 'artifact',
  Magic: 'magic',
} as const;
const rarityMap = {
  Ordinary: 'ordinary',
  Exceptional: 'exceptional',
  Elite: 'elite',
  Unique: 'unique',
} as const;

function compareText(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}

function validElements(value: string): boolean {
  if (value === 'None') return true;
  const parts = value.split(', ');
  return (
    parts.join(', ') === value &&
    parts.length <= elementNames.length &&
    parts.every((part, index) =>
      (elementNames as readonly string[]).includes(part) && parts.indexOf(part) === index)
  );
}

function addOfficialSubtypeIssues(value: string, context: z.RefinementCtx): void {
  if (value === '') return;
  const parts = value.split(', ');
  if (
    parts.join(', ') !== value ||
    parts.length > MAX_SUBTYPES_PER_CARD ||
    parts.some((part) => !SUBTYPE_PATTERN.test(part))
  ) {
    context.addIssue({
      code: 'custom',
      message: 'subTypes must use the audited official grammar',
      params: { diagnosticCode: 'invalid_subtype_grammar' },
    });
    return;
  }
  if (parts.some((part, index) => parts.indexOf(part) !== index)) {
    context.addIssue({
      code: 'custom',
      message: 'duplicate subtype',
      params: { diagnosticCode: 'duplicate_subtype' },
    });
  }
}

const nonnegativeInteger = z.number().int().nonnegative().safe();
const nullableNonnegativeInteger = nonnegativeInteger.nullable();
const thresholdsSchema = z.strictObject({
  air: nonnegativeInteger,
  earth: nonnegativeInteger,
  fire: nonnegativeInteger,
  water: nonnegativeInteger,
});
const metadataSchema = z.strictObject({
  attack: nullableNonnegativeInteger,
  cost: nullableNonnegativeInteger,
  defence: nullableNonnegativeInteger,
  life: nullableNonnegativeInteger,
  rarity: z.enum(['Ordinary', 'Exceptional', 'Elite', 'Unique']).nullable(),
  rulesText: z.string().max(20_000),
  thresholds: thresholdsSchema,
  type: z.enum(['Avatar', 'Site', 'Minion', 'Aura', 'Artifact', 'Magic']),
});
const variantSchema = z.strictObject({
  artist: z.string().max(1_000),
  finish: z.string().max(1_000),
  flavorText: z.string().max(20_000),
  product: z.string().max(1_000),
  slug: z.string().min(1).max(200).regex(PRINTING_ID_PATTERN),
  typeText: z.string().max(1_000),
});
const setSchema = z.strictObject({
  metadata: metadataSchema,
  name: z.string().min(1).max(300),
  releasedAt: z.iso.datetime({ offset: true }),
  variants: z.array(variantSchema).min(1).max(MAX_VARIANTS_PER_SET),
});
const officialCardSchema = z.strictObject({
  elements: z.string().min(1).max(100).refine(validElements, 'elements must use the audited official grammar'),
  guardian: metadataSchema,
  name: z.string().min(1).max(300),
  sets: z.array(setSchema).min(1).max(MAX_SETS_PER_CARD),
  subTypes: z.string().max(1_000).superRefine(addOfficialSubtypeIssues),
});
const officialCardApiSchema = z.array(officialCardSchema).min(1).max(MAX_OFFICIAL_CARDS);

type OfficialCard = z.infer<typeof officialCardSchema>;

function printingRows(card: OfficialCard): Array<Readonly<{ releasedAt: string; slug: string }>> {
  return card.sets
    .flatMap((set) => set.variants.map((variant) => ({ releasedAt: set.releasedAt, slug: variant.slug })))
    .sort((left, right) =>
      Date.parse(left.releasedAt) - Date.parse(right.releasedAt) || compareText(left.slug, right.slug),
    );
}

function adaptCard(card: OfficialCard): RawCard {
  const printings = printingRows(card);
  const first = printings[0]!;
  const elements = card.elements === 'None'
    ? []
    : card.elements.split(', ').map((element) => elementMap[element as keyof typeof elementMap]);
  return {
    sourceCardId: first.slug,
    name: card.name,
    cardType: cardTypeMap[card.guardian.type],
    elements,
    rarity: card.guardian.rarity === null ? null : rarityMap[card.guardian.rarity],
    manaCost: card.guardian.cost,
    attack: card.guardian.attack,
    defense: card.guardian.defence,
    life: card.guardian.life,
    thresholds: {
      air: card.guardian.thresholds.air,
      earth: card.guardian.thresholds.earth,
      fire: card.guardian.thresholds.fire,
      water: card.guardian.thresholds.water,
    },
    rulesText: card.guardian.rulesText,
    subtypes: card.subTypes === '' ? [] : card.subTypes.split(', ').sort(compareText),
    printingSlugs: printings.map(({ slug }) => slug).sort(compareText),
    releasedAt: new Date(first.releasedAt).toISOString().slice(0, 10),
  };
}

/**
 * The card API changed shape after the 2026-08-27 snapshot: characteristics moved to `engine` and
 * every printing is a flat row. Printing details we do not keep (artist, finish, flavor) are still
 * checked, so a further change of shape fails.
 */
const boundedText = z.string().max(1_000);
const printingFinishSchema = {
  finish: boundedText,
  product: boundedText,
  typeline: boundedText,
  flavor: z.string().max(20_000).nullable(),
  artist: z.strictObject({ name: boundedText, slug: boundedText }),
};
const engineFields = {
  type: metadataSchema.shape.type,
  category: boundedText,
  rarity: metadataSchema.shape.rarity,
  slot: boundedText.nullable(),
  rules: metadataSchema.shape.rulesText,
  cost: nullableNonnegativeInteger,
  attack: nullableNonnegativeInteger,
  defense: nullableNonnegativeInteger,
  life: nullableNonnegativeInteger,
  air: nonnegativeInteger,
  earth: nonnegativeInteger,
  fire: nonnegativeInteger,
  water: nonnegativeInteger,
  elements: z.array(z.enum([...elementNames, 'None'])).min(1).max(elementNames.length).refine(
    (elements) => elements.length === 1 || !elements.includes('None'),
    'None may not be combined with an element',
  ),
  subtypes: z.array(boundedText).max(MAX_SUBTYPES_PER_CARD),
  keywords: z.array(boundedText).max(100),
  umbrellas: z.array(boundedText).max(100),
};
const currentCardSchema = z.strictObject({
  id: boundedText,
  name: z.string().min(1).max(300),
  slug: boundedText,
  engine: z.strictObject({ ...engineFields, back: z.strictObject(engineFields).nullable() }),
  printings: z.array(z.strictObject({
    id: boundedText,
    slug: z.string().min(1).max(200).regex(PRINTING_ID_PATTERN),
    printedAt: z.iso.datetime({ offset: true }),
    set: z.strictObject({ name: boundedText, code: boundedText, releasedAt: z.iso.datetime({ offset: true }) }),
    meta: z.strictObject({ ...printingFinishSchema, back: z.strictObject(printingFinishSchema).nullable() }),
  }).superRefine((printing, context) => {
    if (!SET_ORDER.includes(printing.set.code)) {
      context.addIssue({
        code: 'custom',
        path: ['set', 'code'],
        message: 'set code has no reviewed place in the set order',
        params: { diagnosticCode: 'unknown_set_code' },
      });
    }
    if (!printing.slug.startsWith(`${printing.set.code}-`)) {
      context.addIssue({
        code: 'custom',
        path: ['slug'],
        message: 'printing slug must start with its set code',
        params: { diagnosticCode: 'printing_set_mismatch' },
      });
    }
  })).min(1).max(MAX_SETS_PER_CARD),
});
const currentCardApiSchema = z.array(currentCardSchema).min(1).max(MAX_OFFICIAL_CARDS);

type CurrentCard = z.infer<typeof currentCardSchema>;

/** Stable card IDs come from the first printing, so the order lives here, not in the file's dates. */
function firstPrinting(card: CurrentCard): CurrentCard['printings'][number] {
  return [...card.printings].sort((left, right) =>
    SET_ORDER.indexOf(left.set.code) - SET_ORDER.indexOf(right.set.code)
      || compareText(left.slug, right.slug))[0]!;
}

type CurrentFace = Omit<CurrentCard['engine'], 'back'>;

function adaptFace(face: CurrentFace) {
  return {
    cardType: cardTypeMap[face.type],
    elements: face.elements.flatMap((element) => element === 'None' ? [] : [elementMap[element]]).sort(compareText),
    rarity: face.rarity === null ? null : rarityMap[face.rarity],
    manaCost: face.cost,
    attack: face.attack,
    defense: face.defense,
    life: face.life,
    thresholds: { air: face.air, earth: face.earth, fire: face.fire, water: face.water },
    // The file mixes CRLF and LF from card to card, so only the words are kept as meaningful.
    rulesText: face.rules.replaceAll('\r\n', '\n'),
    subtypes: [...face.subtypes].sort(compareText),
  };
}

function faceTags({ category, slot, keywords, umbrellas }: CurrentFace) {
  return {
    category, slot, keywords: [...keywords].sort(compareText), umbrellas: [...umbrellas].sort(compareText),
  };
}

function adaptCurrentCard(card: CurrentCard): RawCard {
  const first = firstPrinting(card);
  const { back, ...front } = card.engine;
  return {
    sourceCardId: first.slug,
    name: card.name,
    ...adaptFace(front),
    printingSlugs: card.printings.map(({ slug }) => slug).sort(compareText),
    releasedAt: new Date(first.printedAt).toISOString().slice(0, 10),
    officialDetails: {
      ...faceTags(front),
      back: back === null ? null : { ...faceTags(back), ...adaptFace(back) },
    },
  };
}

function usesCurrentShape(input: unknown): boolean {
  const first: unknown = Array.isArray(input) ? input[0] : undefined;
  return typeof first === 'object' && first !== null && Object.hasOwn(first, 'engine');
}

export function adaptOfficialCardApiSnapshot(input: unknown): RawCardSnapshot {
  if (usesCurrentShape(input)) {
    const parsed = currentCardApiSchema.safeParse(input);
    if (!parsed.success) raiseZodValidationError(parsed.error);
    return validateRawCardSnapshot({ cards: parsed.data.map(adaptCurrentCard) });
  }
  const parsed = officialCardApiSchema.safeParse(input);
  if (!parsed.success) raiseZodValidationError(parsed.error);
  return validateRawCardSnapshot({ cards: parsed.data.map(adaptCard) });
}

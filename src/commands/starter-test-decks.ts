import type { PrivateCardSnapshot } from '../authority/private-cards.ts';
import type { NormalizedCard } from '../authority/schemas.ts';
import { createCardNameIndex, lookupListedName } from '../ingestion/card-name-index.ts';
import type { StarterDeckList } from './starter-deck-presets.ts';

/** What a test deck plays in place of the copies of one missing card. */
export type StandIn = Readonly<{ card: string; copies: number; playedAs: Readonly<Record<string, number>> }>;
export type TestDeck = Readonly<{ list: StarterDeckList; standIns: readonly StandIn[] }>;

export const TEST_DECK_NOTE = 'Decks ending in -test are not the real decks. The listed cards were replaced by extra copies '
  + 'of other cards from the same deck. Use these games only to find bugs in the cards that are present.';

/**
 * Fills the gaps in a blocked deck with extra copies of its own playable cards, so that those cards can be
 * tried before the last ones work. Nothing is invented: every stand-in is a real card under its own name.
 * Returns undefined when nothing needs filling, or when something other than a missing binding blocks the deck.
 */
export function fillWithStandIns(
  list: StarterDeckList,
  authority: PrivateCardSnapshot,
  playable: (cardId: string) => boolean,
): TestDeck | undefined {
  const index = createCardNameIndex(authority.cards);
  const find = (name: string): NormalizedCard | undefined => {
    const { cards } = lookupListedName(index, name);
    const [only] = cards.length === 1 ? cards : [];
    return authority.cards.find((card) => card.stableId === only?.stableId);
  };
  const avatar = find(list.avatar);
  if (avatar === undefined || !playable(avatar.stableId)) return undefined;

  const standIns: StandIn[] = [];
  const fill = (zone: Readonly<Record<string, number>>): Record<string, number> | undefined => {
    const cards = Object.keys(zone).map((name) => ({ card: find(name), name }));
    if (cards.some(({ card }) => card === undefined)) return undefined;
    const present = cards.filter(({ card }) => playable(card!.stableId));
    if (present.length === 0) return undefined;
    const filled = Object.fromEntries(present.map(({ name }) => [name, zone[name]!]));
    for (const { card, name } of cards) {
      if (playable(card!.stableId)) continue;
      const playedAs: Record<string, number> = {};
      for (let copy = 0; copy < zone[name]!; copy += 1) {
        // Closest first: within the copy limit, same type, shared element, similar cost, then an even spread.
        const rank = ({ card: other, name: otherName }: (typeof present)[number]): readonly number[] => {
          const limit = other!.rarity === null ? Infinity : authority.format.copyLimits[other!.rarity];
          return [
            Number(filled[otherName]! >= limit), Number(other!.cardType !== card!.cardType),
            Number(card!.elements.length > 0 && !card!.elements.some((element) => other!.elements.includes(element))),
            Math.abs((other!.manaCost ?? 0) - (card!.manaCost ?? 0)), filled[otherName]!,
          ];
        };
        const [best] = [...present].sort((a, b) => {
          const left = rank(a);
          const right = rank(b);
          const at = left.findIndex((value, position) => value !== right[position]);
          return at < 0 ? (a.name < b.name ? -1 : 1) : left[at]! - right[at]!;
        });
        filled[best!.name] = filled[best!.name]! + 1;
        playedAs[best!.name] = (playedAs[best!.name] ?? 0) + 1;
      }
      standIns.push({ card: name, copies: zone[name]!, playedAs });
    }
    return filled;
  };
  const atlas = fill(list.atlas);
  const spellbook = fill(list.spellbook);
  if (atlas === undefined || spellbook === undefined || standIns.length === 0) return undefined;
  // A collection needs no fixed size, so what is missing there is left out.
  const collection = Object.fromEntries(Object.entries(list.collection ?? {})
    .filter(([name]) => playable(find(name)?.stableId ?? '')));
  return {
    list: {
      ...list, atlas, label: `${list.label}, test deck, not the real deck`, spellbook,
      ...(list.collection === undefined ? {} : { collection }),
    },
    standIns,
  };
}

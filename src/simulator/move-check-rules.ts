/** Short rule statements for the move checker, in our own words.
 * They only help a reader judge a finished move. Rust alone decides what is legal. */
export type CheckRule = Readonly<{ id: string; text: string }>;

export const CHECK_RULES = [
  { id: 'turn-start', text: 'When a player\'s turn starts, their own units untap unless a card says otherwise, and their mana is set to one for each site they control, plus or minus what cards say. The other player\'s units do not untap.' },
  { id: 'turn-end', text: 'At the end of every turn, all damage on every minion goes away. Effects that last "this turn" end. Minions of the player whose turn ends lose summoning sickness.' },
  { id: 'draw', text: 'After their turn starts, the active player draws exactly one card, from the atlas (sites) or the spellbook (spells). Any other draw needs a card or an avatar ability that says so.' },
  { id: 'cast-cost', text: 'Casting a spell uses up mana equal to its cost, no more and no less. The caster needs that much mana. Mana is only gained or spent for a stated reason.' },
  { id: 'threshold', text: 'To cast a spell, the player\'s affinity in each element must be at least the threshold on the card. Affinity comes from the sites and other sources they control and is not used up.' },
  { id: 'summon', text: 'A minion is summoned to a site its player controls unless its card allows another place. It arrives untapped and with summoning sickness.' },
  { id: 'play-site', text: 'Playing a site from hand taps the avatar, so the avatar must be untapped. A player\'s first site goes at their avatar\'s square. Later sites go on an empty square directly next to (not diagonal from) a site they already control.' },
  { id: 'move-ready', text: 'To use Move and Attack a unit must be untapped, and a minion must not have summoning sickness unless it has Charge. Using it taps the unit, even if it stays in place or does not attack.' },
  { id: 'move-distance', text: 'A unit moves at most one step, plus any extra movement it has. A step goes to a square directly next to it, not diagonally. Units without a special ability stay on sites and cannot enter the void.' },
  { id: 'airborne', text: 'An airborne unit may also step diagonally. A unit that is not airborne cannot attack an airborne minion, and cannot intercept one unless it is ranged.' },
  { id: 'stealth', text: 'Opponents cannot attack, intercept, defend against or target a unit with stealth, and projectiles pass it. It loses stealth when it strikes, deals damage, or finishes casting or using an ability.' },
  { id: 'attack-target', text: 'After moving, a unit may attack one enemy unit or enemy site in the square it stands on and in the same region. It may also decline.' },
  { id: 'defend', text: 'When an attack is declared, the other player\'s untapped units that can move to that square may join as defenders, which taps them. If there are defenders, the original target may leave the fight.' },
  { id: 'intercept', text: 'If a unit moves and does not attack, untapped enemy units already in that square may intercept and fight it, which taps them.' },
  { id: 'fight', text: 'In a fight both sides strike at the same time, each dealing damage equal to its attack power, unless a card changes this. The attacker splits its damage among several opponents. A disabled unit does not strike.' },
  { id: 'site-attack', text: 'If a site is attacked and nobody defends, its controller loses life equal to the attacker\'s attack power. The attacker takes no damage and the site stays.' },
  { id: 'minion-death', text: 'A minion with damage equal to or above its defence power dies. A minion with less damage than that survives.' },
  { id: 'lethal', text: 'A minion that takes any damage from a source with Lethal dies.' },
  { id: 'cemetery', text: 'A minion that dies, a site that is destroyed, and a spell that has finished go to the cemetery of the card\'s owner. Tokens leave the game instead.' },
  { id: 'avatar-life', text: 'Damage to an avatar takes that much life. At 0 life the avatar is at Death\'s Door and cannot be hurt again that turn. Damage on a later turn is the death blow and loses the game. Losing life is not damage and cannot be the death blow.' },
  { id: 'ranged', text: 'A ranged unit may tap to shoot in a straight line instead of moving and attacking. The shot reaches one square away unless a card says more, hits the first unit it can hit, and that unit does not strike back.' },
  { id: 'ward', text: 'Ward stops the next damage or destruction, or an opponent\'s targeting effect, and is then used up.' },
  { id: 'genesis', text: 'A card\'s Genesis ability happens in full when it enters the realm, and only then.' },
  { id: 'deathrite', text: 'A minion\'s Deathrite happens when it dies, unless it was already silenced or disabled.' },
  { id: 'artifact', text: 'Artifacts are carried by a unit or lie at a location. A carried artifact moves with its bearer and is dropped where the bearer dies.' },
  { id: 'region', text: 'Units on the surface, underground, underwater and in the void do not meet each other. Changing region needs an ability or effect that allows it.' },
  { id: 'card-text', text: 'Each card does exactly what its text says, with the numbers, targets and order it states. Card text beats the general rules.' },
  { id: 'nothing-else', text: 'Only what the move, the rules and the cards call for may change. Nothing else on the board, in a hand or in a life total changes by itself.' },
] as const satisfies readonly CheckRule[];

export type CheckRuleId = (typeof CHECK_RULES)[number]['id'];

const BY_KIND: Readonly<Record<string, readonly CheckRuleId[]>> = {
  'end-turn': ['turn-end', 'turn-start'],
  draw: ['draw'],
  'draw-site': ['draw'],
  'draw-spell': ['draw'],
  'play-site': ['play-site', 'genesis'],
  'summon-minion': ['cast-cost', 'threshold', 'summon', 'genesis'],
  'cast-magic': ['cast-cost', 'threshold', 'minion-death'],
  'begin-chain-magic': ['cast-cost', 'threshold'],
  'extend-chain-magic': ['cast-cost'],
  'resolve-chain-magic': ['cast-cost', 'minion-death'],
  'cast-aura': ['cast-cost', 'threshold'],
  'cast-artifact': ['cast-cost', 'threshold', 'artifact'],
  'move-and-attack': ['move-ready', 'move-distance', 'airborne'],
  'declare-attack': ['attack-target', 'airborne', 'stealth'],
  'decline-attack': ['attack-target', 'intercept'],
  defend: ['defend', 'move-distance', 'airborne'],
  'close-defend': ['defend', 'fight', 'minion-death', 'stealth'],
  intercept: ['intercept', 'airborne', 'stealth'],
  'close-intercept': ['intercept', 'fight', 'minion-death', 'stealth'],
  'allocate-strike': ['fight', 'minion-death', 'stealth'],
  'shoot-projectile': ['ranged', 'minion-death', 'stealth', 'move-ready'],
};

const BY_EVENT: Readonly<Record<string, readonly CheckRuleId[]>> = {
  'avatar-life-lost': ['avatar-life'],
  'avatar-reached-deaths-door': ['avatar-life'],
  'death-blow': ['avatar-life'],
  'damage-dealt': ['minion-death'],
  'fight-started': ['fight', 'minion-death', 'stealth'],
  'minion-died': ['minion-death', 'cemetery', 'deathrite'],
  'minion-summoned': ['summon', 'genesis'],
  'site-destroyed': ['cemetery'],
  'undefended-site-struck': ['site-attack', 'avatar-life', 'stealth'],
  'ward-broken': ['ward'],
};

/** Picks the few rules that bear on a move from what it did and from words on the cards involved. */
export function rulesForMove(input: Readonly<{
  actionKind: string;
  avatarDamaged: boolean;
  cardText: string;
  eventTypes: readonly string[];
}>): readonly CheckRule[] {
  const ids = new Set<CheckRuleId>(BY_KIND[input.actionKind] ?? []);
  for (const type of input.eventTypes) for (const id of BY_EVENT[type] ?? []) ids.add(id);
  if (input.avatarDamaged) ids.add('avatar-life');
  const text = input.cardText.toLowerCase();
  for (const [word, id] of [
    ['lethal', 'lethal'], ['stealth', 'stealth'], ['ward', 'ward'], ['airborne', 'airborne'],
    ['deathrite', 'deathrite'], ['genesis', 'genesis'], ['burrow', 'region'], ['submerge', 'region'],
    ['voidwalk', 'region'], ['ranged', 'ranged'],
  ] as const) if (new RegExp(`\\b${word}`, 'u').test(text)) ids.add(id);
  ids.add('card-text').add('nothing-else');
  return CHECK_RULES.filter(({ id }) => ids.has(id));
}

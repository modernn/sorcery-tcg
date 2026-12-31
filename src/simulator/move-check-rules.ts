/** Short rule statements for the move checker, in our own words.
 * They only help a reader judge a finished move. Rust alone decides what is legal. */
export type CheckRule = Readonly<{ id: string; text: string }>;

export const CHECK_RULES = [
  { id: 'turn-start', text: 'When a player\'s turn starts, all their own cards untap unless a card says otherwise. The other player\'s cards do not untap. A player has mana only on their own turn: one for each site they control, plus or minus what cards say. Gaining a site or other mana source during the turn adds its mana at once, and losing one takes its mana away at once.' },
  { id: 'turn-end', text: 'At the end of every turn, end-of-turn abilities happen first. Then all damage on every minion goes away and effects that last "this turn" end. Summoning sickness ends for every minion that entered during that turn, whoever controls it.' },
  { id: 'draw', text: 'After their turn starts, the active player draws exactly one card, from the atlas (sites) or the spellbook (spells). The player who goes first skips this draw on their first turn. Any other draw needs a card or an avatar ability that says so. An avatar can normally tap to draw a site instead of playing one.' },
  { id: 'cast-cost', text: 'Casting a spell uses up mana equal to its cost, no more and no less. The caster needs that much mana. Mana is only gained or lost for a stated reason. One reason is losing a site or other mana source, for example by sacrificing it: its mana goes with it.' },
  { id: 'threshold', text: 'To cast a spell, the player\'s affinity in each element must be at least the threshold on the card. Affinity comes from the sites and other sources they control and is not used up.' },
  { id: 'summon', text: 'A minion cast from hand arrives on the surface of a site its player controls unless a card allows another place. Submerge also allows underwater at a water site, and Burrowing underground at a land site. A minion put into the realm by an effect goes where that effect says. Minions arrive untapped and with summoning sickness, but one with Charge can act anyway.' },
  { id: 'play-site', text: 'Playing a site with the avatar\'s ability taps the avatar, so it must be untapped. Sites played by other effects need no tap. A player\'s first site goes at their avatar\'s square. Later sites go on a square with no site, or on Rubble, directly next to (not diagonal from) a site they already control. Units may already be there. The new site\'s mana can be used at once.' },
  { id: 'move-ready', text: 'To use Move and Attack a unit must be untapped, and a minion must not have summoning sickness unless it has Charge. Using it taps the unit, even if it stays in place or does not attack.' },
  { id: 'move-distance', text: 'With Move and Attack or Defend, a unit moves at most one step, plus any extra movement it has. A step goes to a square directly next to it, not diagonally. Special abilities may allow diagonal steps or a change of region. Minions need Voidwalk to enter the void. Avatars can never enter the void, underground or underwater.' },
  { id: 'airborne', text: 'On the surface, an airborne unit may also step diagonally, only another airborne unit can choose it as an attack target, and only airborne or ranged units can intercept it. Any unit may still defend against an attack made by an airborne unit.' },
  { id: 'stealth', text: 'Opponents cannot attack, intercept or target a minion with stealth, cannot defend against its attacks, and projectiles pass it. It loses stealth after it strikes, deals damage, casts a spell or uses a special ability. Moving, defending or intercepting does not remove stealth until it strikes.' },
  { id: 'attack-target', text: 'After moving, a unit may attack one enemy unit in the square it stands on and in the same region, or the enemy site there if it is on the surface. It may also decline.' },
  { id: 'defend', text: 'When an attack is declared, the other player\'s untapped units that can move to that square and region, or are already there, may join as defenders, one at a time. Defending taps them, so a minion with summoning sickness cannot defend. Once a unit defends, an attacked site leaves the fight. An attacked unit may stay or leave, as the defending player chooses.' },
  { id: 'intercept', text: 'If a unit uses Move and Attack and does not attack, even if it stayed in place, untapped enemy units already in its final square and region may intercept and fight it. Intercepting taps them, so a minion with summoning sickness cannot intercept. Interceptors do not move.' },
  { id: 'fight', text: 'In a fight both sides strike at the same time, each dealing damage equal to its attack power, unless a card changes this. A unit that fights several opponents splits its damage among them. Being attacked does not tap a unit, and a tapped or summoning-sick unit still strikes back. A disabled unit does not strike.' },
  { id: 'site-attack', text: 'If a site is attacked and nobody defends, its controller loses life equal to the damage the attacker\'s strike deals, normally its attack power. The attacker takes no damage and the site stays.' },
  { id: 'minion-death', text: 'Damage on a minion adds up during the turn. A minion that has taken damage equal to or above its defence power dies. With less damage it survives, unless something Lethal or an effect kills it. Zero damage kills nothing.' },
  { id: 'lethal', text: 'A minion that takes any damage from a source with Lethal dies.' },
  { id: 'cemetery', text: 'A minion that dies, a site that is destroyed, and a magic spell that has finished go to the cemetery of the card\'s owner. A destroyed site leaves a Rubble token in its place. Minion, artifact and aura spells enter the realm instead. Tokens that leave the realm are banished, not put in a cemetery.' },
  { id: 'avatar-life', text: 'Damage to an avatar takes that much life, down to 0. At 0 life the avatar is at Death\'s Door: its life cannot go up again, and it cannot die that turn. Damage on a later turn is the death blow and loses the game. Losing life is not damage and cannot be the death blow.' },
  { id: 'ranged', text: 'A ranged unit may tap to shoot instead of using Move and Attack, which it can still use normally. The shot goes horizontally or vertically in the same region and reaches one square away unless a card says more. It hits the first unit it can hit, friend or enemy, but ignores friends in the shooter\'s own square. The hit unit is struck and does not strike back. Shots cannot hit sites.' },
  { id: 'ward', text: 'Ward stops the next damage or destruction from anyone, or the effect of an opponent\'s spell or special ability that targets the warded card, and is then used up. A warded unit can still be attacked. Its Ward then stops the damage.' },
  { id: 'genesis', text: 'A card\'s Genesis ability happens when it enters the realm, and only then. It follows its text, including any choices, and other effects may happen before it finishes.' },
  { id: 'deathrite', text: 'A minion\'s Deathrite happens when it dies, before it goes to the cemetery. It does not happen if the minion was already disabled, or if it was printed on the card and the minion was silenced.' },
  { id: 'artifact', text: 'Artifacts are carried by a unit or lie at a location. A carried artifact moves with its bearer and stays behind where the bearer dies or leaves the realm. Monuments and artifacts that are also minions cannot normally be carried.' },
  { id: 'region', text: 'Units on the surface, underground, underwater and in the void do not normally attack, target or meet each other. Effects on a square or a site may reach across. Changing region needs an ability or effect that allows it.' },
  { id: 'card-text', text: 'Each card does what its text says, with the numbers, targets and order it states. Card text beats the general rules, and text that forbids something beats text that allows it.' },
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
  'site-destroyed': ['cemetery', 'turn-start'],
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
  // Damage that wrongly did nothing leaves no change on the board, so the log has to bring in these rules.
  if (input.eventTypes.some((type) => /damage|strike|struck/u.test(type))) ids.add('avatar-life').add('minion-death');
  const text = input.cardText.toLowerCase();
  for (const [word, id] of [
    ['lethal', 'lethal'], ['stealth', 'stealth'], ['ward', 'ward'], ['airborne', 'airborne'],
    ['deathrite', 'deathrite'], ['genesis', 'genesis'], ['burrow', 'region'], ['submerge', 'region'],
    ['voidwalk', 'region'], ['ranged', 'ranged'],
  ] as const) if (new RegExp(`\\b${word}`, 'u').test(text)) ids.add(id);
  ids.add('card-text').add('nothing-else');
  return CHECK_RULES.filter(({ id }) => ids.has(id));
}

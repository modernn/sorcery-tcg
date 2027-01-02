# Card checks

A card check plays one card on a small board and compares what happened with what the
rules say should happen. Checks are made from the card's verified data and a set of
templates, one per engine piece. Nobody writes a check for a single card.

The expected result is written from the rules and the card data. It never comes from
running the engine or from reading its code. A failed check means one of two
independent readings is wrong, not that the engine is.

    pnpm exec node src/commands/run-card-checks.ts --cards <file under .local/authority> \
      --engine <session-json binary> --output-id <name>

Card data, scenarios and results stay under `.local/authority/`. The printed summary has
card names, template names and counts only.

| Card status | Meaning |
| --- | --- |
| `pass` | Every part of the card has a template and every check passed |
| `fail` | At least one check gave a different result |
| `unsupported` | The engine has no data for the card, or refused something it needs |
| `incomplete` | What ran passed, but part of the card has no template or its board could not be reached |

## What it does not cover

- Two real cards affecting each other. Only invented supporting cards share the board.
- Random outcomes, order of simultaneous triggers, and saving in the middle of a choice.
- Attack and defense in a fight. They are only compared as numbers with the card data.
- Effects that build on each other in one ability (the second counts what the first
  changed). These need a `scene`, which describes a whole board by hand.

## The board

Columns A to E, rows 1 to 4. North's avatar starts on C4 and south's on C1. North is
the player being tested and it is always the start of north's main phase, with every
card in the realm untapped and there since before this turn. The board is reached by
legal play, so each site must connect to its owner's other sites.

- `cards`: invented supporting cards by name, each one physical card. A plain minion is
  `{"cardType":"minion","attack":1,"defense":3,"manaCost":0,"summonToAnySite":true,"thresholds":{"air":0,"earth":0,"fire":0,"water":0}}`.
  A plain site is `{"cardType":"site","elements":[]}`. The real card is called `subject`.
  Avatars are `north-avatar` and `south-avatar` (attack 1, 20 life) unless replaced.
- `realm`: `{"name","seat","at"}` for each card already in play. Minions stand on the surface.
- `hand`: names in north's hand.
- `mana`: how many sites north controls, so also north's mana. Blank sites fill the
  number. When the real card starts in play, this must be at least its cost. `affinity` gives how many of them provide each element. Named sites count towards it, and blank ones provide the rest.
- `clear`: cells that must stay without a site.
- `rubble`: cells with Rubble on them, each beside a site that north has. Rubble shows in `realm.tokens` as `rubble@B3`.
  Pick it by its cell.
- A minion's cell needs a site. A blank site is added there if none is named.

## Moves

`{"act","card","at","picks"}`. `act` is `play`, `activate`, `move`, `attack`, `choose`,
`decline`, `draw` or `end-turn`. `picks` lists everything the player chooses: names of
cards, a cell such as `C3`, a location such as `C3:underwater`, `zone:atlas`, or
`direction:north`. North is toward row 4. Picks may be answered in one step or several.
How several cards are split between the decks is `split:1-2`: one from the atlas, two from the
spellbook. In a mixed split the next pick, such as `zone:atlas`, is the deck that the next card comes from.
An optional part of an ability is `{"act":"choose","card":…}` for yes and `{"act":"decline"}` for no.

A step of `when` may also have `refuses`, a list of moves that must not be offered just before that step is taken.

## Expected result

`then` maps a path to `{"to": value}` or `{"by": change}`. Every change must be listed,
because an unlisted change fails the check.

- A card: `name.zone` (`hand`, `realm`, `cemetery`, `spellbook`, `atlas`, `banished`), `.at`, `.region`,
  `.controller`, `.damage`, `.tapped`, `.stealth`, `.ward`, and `.granted` for what it has been given for a time, sorted,
  such as `["airborne", "movement 1"]`. `.skips-next-untap` is `true` while a unit owes one. `.flooded` says whether an ability or a
  spell has flooded a named site, also one that already has water. The engine doesn't show it for a flood that comes from an aura or a minion, so check that by what the site then allows. When a card changes zone, list only the zone.
- An aura's `.at` is its cell, or a sorted list of cells when it lies on several. An aura that acts by itself every turn is
  cast from the hand, not placed in `realm`, where it would already act during setup. Where it has been isn't shown.
- A player: `north.life`, `.mana`, `.hand-spells`, `.hand-sites`, `.spellbook`, `.atlas`,
  `.cemetery` (sizes), `.at-deaths-door`.
- `realm.tokens`: list of `name@cell/controller`.

Damage to an avatar is loss of its player's life.

## Templates

JSON arrays in `src/commands/card-checks/templates/`. Three kinds:

**entry**: how an ability starts and what that costs. `match` is
`{"type": card type, "ability": the ability without "target" and "effects"}`, or
`"ability": null` for a permanent simply entering play. `places` names cells relative to
the source, and must include `here`, `adjacent`, `diagonal` (nearby, not adjacent),
`far` (not nearby). `move` is the move without picks. `then` has the cost and the card's own change of zone.

**effect**: one effect of an ability. `match` is `{"target": the ability's target list, if it has one, "effect": the effect}`.
It adds the supporting cards, picks and results that this effect needs, including
bystanders that must not be affected.

**scene**: whole scenarios for a keyword or ability that cannot be built from parts.
`match` is `{"keyword": …}` or `{"type": …, "ability": …}`. A keyword match may add `"with": ["stealth"]` or
`"without": ["stealth"]`, naming other keywords the card must have or must not have. `scenes` is a list of
`{"variant", "mana", "cards", "realm", "hand", "offers", "refuses", "when", "then", …}`.

Two more fields help with what isn't known beforehand. `"top": {"atlas": ["name"]}` (or `spellbook`, one card
each) makes a named card the next one that north draws. `"oneOf": [{…}, {…}]` lists every result that something
random may have, each on top of `then`. The check is repeated with other shuffles. It passes when nothing else
happens and every listed result has come up.

A generated check joins one entry with every effect of the ability. Changes to the same
number are added. Anything else that two parts both change is reported as a gap.

Every `scene` template that matches is run, so a later set of boards adds to an earlier one.

`match` is exact: a detail in the data that the pattern leaves out means no match. In a
pattern `"$n"` captures a value. Elsewhere `"$n"` repeats it and a string starting with
`=` is a sum, such as `"=n+1"` or `"=-cost"`; `"=cost|3"` is the larger of two. `cost`, `attack`, `defense` and `life` come
from the card. `"@adjacent"` is a place from the entry.

Each entry and effect has `nearMisses`: the same check with exactly one relevant fact
changed (`mana`, `affinity`, `cards`, `realm`, `hand` or `picks`, each replacing that field of the
same template). `expect` is `refused` (the play must not be offered) or `changes` (it is legal but
gives the `then` listed there instead).

`rules` lists identifiers of the rules entries used, never their text. `author` is who wrote the template.

## Converting checked data into engine data

`node src/commands/convert-cards.ts --cards <verified rows> --extensions <shape file> --notes <read notes> --engine <session-json> --output-id <id>`
turns verified rows into engine data and writes `.local/authority/converted-cards/<id>.json`:
`{schemaVersion, status: "unreviewed", sources, cards: [{cardId, name, facts}], refused: [{cardId, name, reasons}]}`.

- The output is always unreviewed. It never goes into `bindings/reviewed.json`, which records that a person
  compared a card with its text.
- The converter (`card-checks/convert.ts`) works part by part and knows no card names. A card with one part it
  can't say is refused with every missing part named. It is never loaded without that part.
- Any field the converter doesn't read refuses the card, and so does a note or an open point. It can't notice
  text that was lost before the row was written.
- `--notes` names the notes a person has read, `{"<card>": {"notesSha256", "means"}}`. `means` is `squares-at-once`, or
  `nothing-more` when the note only says what the abilities already say. Damage written
  square by square becomes one operation only with that note.
- A row may name a token or another card that has no row in the file, if the installed card data has it. The engine
  then reads the new card beside that token's data.
- `--hold <card>`, once per card, keeps back a card whose checks haven't passed yet. It is listed as refused.
- Every converted card is loaded by the engine before it is written. A card the engine refuses is refused.
- Whatever loads this file must not fall back to an older entry for a card in `refused`. The command lists the
  refused cards that have one under `refusedWithOlderEntry`. Such an entry loads only if a person names the card.
- The command also names fields that differ from reviewed data and from the card snapshot.
- `run-starter-gauntlet.ts --converted <that file>` plays starter decks with it. Cards newer than the installed
  snapshot need `--card-snapshot <revision>`. The installed bindings don't change: a reviewed card plays there only
  if it is the same in both snapshots, its text included. `--official-details <file>`, `{"cards": [{"name",
  "keywords", "umbrellas"}]}`, names the official keywords a person has read. A card with others is refused.
- `run-card-checks.ts --facts <that file>` runs the checks on converted data only: a card the converter
  refused is unsupported, even if older data exists. Whoever changes the converter must
  not write the checks, so one mistake can't pass both.

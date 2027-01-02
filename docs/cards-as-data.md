# Cards as data

This is the active way of working. It replaces the per-card binding and validation
loop in [shared rule behaviors](shared-rule-behaviors.md), which stays as a record of
how the existing engine slices were built.

## Why the change

Measured on the private catalog on 2026-12-30:

- 258 of 1,100 cards admitted. 239 on September 26, 258 on October 13, 258 since.
- Receipts were pinned to a hash of all engine source and tests, so 3 admitted cards
  counted as validated on the current engine.
- 1,602 requirement IDs, of which 1,069 blocked exactly one card.
- 983,000 evidence files for those 258 cards.

A timed pilot the same night translated all 842 unbound cards into compositions of
shared primitives twice, independently, in 8 and 4 minutes. 821 cards needed 287
primitives, and the vocabulary stopped growing: the last 200 cards added 15. Where
the two translations agreed, a 30-card sample had no errors. The engine could run
6 of those cards through `AbilityProgram`, because most of its behaviour lives in
card-shaped legacy facts that cannot be combined. That gap is the work.

## The loop

1. **Translate.** Two independent translators turn every card's full printed text,
   card rulings and Codex references into data over the primitive registry. Private
   files only. Agreement admits the data. Disagreements go to a third reviewer. A
   clause that no primitive expresses is recorded as unresolved, never approximated.
2. **Rank.** From the agreed data, compute the backlog: each missing primitive and
   each legacy fact still to lift, ordered by complete cards unlocked.
3. **Build the next primitive.** Add it to `AbilityProgram` (`ability.rs`), execute
   it in the shared runner (`game/effect.rs`), lower any legacy fact that it covers
   (`game/ability.rs`) and delete the legacy branch. Prove it once.
4. **Compute status.** A card is supported when all its primitives exist and the
   suite passes at HEAD. Loading a card with anything else fails closed.

Steps 1 and 2 are minutes and are rerun whenever cards or rules change, including a
new set. Step 3 is the only engineering.

## Rules for the vocabulary

- A primitive is atomic: one verb or one predicate. Numbers, elements, subtypes,
  keywords, zones and card references are arguments.
- Sequence, optional, for-each, choose, if and repeat are control flow, shared by all.
- Argument names, order and enumerations are fixed per primitive so one meaning has
  one spelling.
- A printed damage diagram or other information absent from the text is a source
  gap. Park the card until the source is supplied.

## What is kept

The Rust engine, deterministic sessions, checkpoints, replay, batch and search. The
existing rule tests, which are the regression net for every lift. The source
reviews. The private authority boundary in [external reuse](external-reuse-policy.md).

## What is dropped

Per-card receipts, engine-hash pinning, manual revalidation after commits, per-card
design packets, and the stored tracker statuses as a gate. The tracker can still
index cards; it no longer decides anything.

## First lift, as a worked example

`MagicEffect::TapTargetMinion` became `Effect::Tap` on a declared target. The
change touched five files, removed the legacy resolution branch, and the existing
tap proofs passed unchanged.

## Trigger entries

`atEndOfControllerTurnProgram` on a minion runs an `AbilityProgram` at the end of its
controller's turn, before end-phase cleanup. `atStartOfControllerTurnProgram` runs one
at the start of that turn, after untapping and mana and before the draw. All programs
due at one boundary join one batch: the controller orders them, declares targets while
ordering, and a source that has left the realm drops its waiting program.

The engine refuses to guess where the rules are silent or a legacy fact still resolves
outside the batch. It reports an unsupported mechanic when a waiting source loses its
ability or changes controller, when a trigger is gained while the boundary's triggers
resolve, and when a legacy trigger is due at the same boundary as an authored one.
Lifting those legacy facts removes the last case.

Whatever a cost sets off, such as a death when banished cards made a minion stronger, resolves
before the ability starts, and a source that is gone by then does nothing. `banish-dead` loads
only if every minion in the game lists its `elements`. While an untapped Avatar stands over the
void and could play a site under itself, only that is offered, beside any attack a minion must
make. Two assumptions the rules do not settle: two skipped untaps on one minion are the same
one, and a flood `until-used-again` stays when a new use finds nothing to flood.

The end-of-turn life gain, life loss and "damage each other unit here" facts are lifted:
each compiles into a program and joins the batch. A card cannot combine them, because
they would not say whether they are one ability or several: write one combined ability as
a program. When no authored program is due, the facts still outside the batch keep fixed
places: site life loss before it, then deaths, Auras, untapping and Stealth after it.

## Activated abilities

`activatedProgram` on a minion lists a `cost` (tap the minion, pay mana), an optional
`once-per-turn` limit, and the `program` it runs. Its controller may use it on their own
turn while nothing else is waiting. Only a tap cost waits for summoning sickness, and
Charge lifts that. The minion's Stealth ends once the whole ability has resolved, or as
soon as it damages something, even if all of that damage is prevented.

A minion's cost may be `break-stealth`: it needs its Stealth mark, loses it before the program
runs and is not tapped. `once-per-game` lets that one stay in the realm use the ability once.

`requires` names the affinity its controller must have when the ability is used:
`{"affinity": "fire", "atLeast": 3}`, or a list of two or more such objects that must all hold at
once. It is asked once, spends nothing, and works for a minion, an Avatar and a site.

An ability with neither a cost nor a limit is refused at load, and so is one that may give
its own minion Stealth, because the rules do not say whether the minion would keep it. If
the source leaves partway through, the remaining steps still happen, but the engine reports
an unsupported mechanic for a step that needs the source's location.

A site can carry `activatedProgram` too, for now only to choose and flood a site for free, or
to damage every unit at the sites near it (`"area": "sites-near-source"`, every region, its
own square and Rubble included). For the damage it may pay `sacrifice-self`: the site stays
until the ability and the deaths it caused have resolved, then becomes Rubble and its square
settles. A site has nothing to tap, and it cannot use the ability while its
abilities are lost. The turn's use belongs to that exact site: it stays used if the site moves
or changes controller, and a site that leaves and comes back starts fresh.

## Disabled units

`disable` may name any unit, or a group with Avatars in it. An Avatar is never disabled by an
effect that does not name Avatars, so it is left as it is and the other steps still reach it. A
program that disables Avatars alone is refused.

`"disabled": true` limits a declared `unit` target, or a query with `kind` `minion`, to minions
that are disabled now, whatever disables them. On a `minion-or-artifact` target it limits the
minions and leaves every artifact in. A target's limit is asked again when the ability starts; a
query is read when its step runs. A continuous effect cannot ask it, because its answer could
change what it asks about.

## Continuous effects

`staticProgram` on a minion lists effects that never resolve. The engine reads them each
time it computes the value they change, from every source in the realm that still has
its printed abilities. The first effect is `mod-power`: each unit matching `recipients`
has `amount` more power. `"recipients": "self"` means the source alone. With `per`
(`{"count": <units>}` or `{"sites": <sites>}`) the amount is multiplied by what is counted
at that moment; `{"cemetery": {"subtype"?, "cardId"?}}` counts cards in the cemetery of
the source's controller. `grant-keyword` gives each matching minion `airborne`, `charge`
or `lethal` as a granted ability: the recipient's Silence leaves it, the source's Silence
ends it. A program-level `"condition": "source-has-ward"` (or `source-has-stealth`) switches every effect of the
program on only while the source holds a Ward mark. Amounts are positive; lowering power
waits for a rule on when a minion that falls to its damage dies. A minion about to enter is asked as if it already stood there: it is its own source and
every count includes it. A minion that will arrive disabled or under Silence brings no effects, and
one being summoned from a cemetery is no longer counted there. The manifest must make
every query answerable: an effect that reads subtypes needs subtype metadata on every
minion in the game, or only on the named card when a cemetery count gives a `cardId`. A
`cardId` that is not in the game counts zero. Each shape has one spelling: no arrays in
place of objects, no objects in place of words. A continuous effect has no declared location, so `recipients`
is either near the source (`"area": "source", "relation": "nearby"`, the source's own
region) or across the realm (`"area": {"realm": {...}}`).

The legacy facts `otherNearbyAlliesPowerBonus` and `otherControlledMortalsPowerBonus`
are lowered into the same effects when read, so one rule decides who is affected, for a
unit in the realm, an Avatar, and a minion about to enter. A card cannot mix them with
`staticProgram`.

`per` may also be `{"bodyOfWater": "source"}`: the water sites joined edge to edge with the
source's own site, whoever controls them, flooded Rubble included, and zero off water. A site
whose affinity a minion switches off is not water. The
source must occupy one site. `Game::body_of_water` answers the same question for other pieces.
`{"connectedLand": "source"}` counts land sites the same way, dry Rubble included, and is zero
when the source is not at a land site.

`{"op": "flood", "site": "source"}` makes the site or Rubble the source is on or under a water
site in addition to what it was, whoever controls it. The flood moves with the source and is not
an attached flood: it stops when the source leaves, is silenced or disabled, and it does nothing
at a site that cannot be modified. Its age among the Flood and Drought effects is when the source
entered the realm, even after it moves (`position.flood_sources`). It must be the only effect. The
source occupies one site, cannot burrow, and cannot depend on the terrain to have its abilities.

`{"op": "gain-control", "recipients": {"area": {"realm": {}}, "kind": "minion", "subtype": "..."}}`
gives the source's controller every minion of that subtype, on either side and in any region,
itself included. `game/control.rs` works the controllers out again between events, before
power and deaths: from the player each minion entered under, then each source, oldest arrival
first. So an older source takes a younger one, an arrival changes sides before its Genesis, and
everything goes back when the source leaves or loses its abilities. The minion keeps its damage,
marks, tapping and sickness, and carried artifacts go with it. Control by arrival order alone is
right only while nothing else changes control, so a game is refused if it also has another card
that changes control, a second controlled subtype, or such a source that is a token or lacks the
subtype. A change of sides during an unfinished move, before an attack's fight, or while the
minion's trigger waits is reported as unsupported.

`prevent-damage` stops damage to the minion itself: all of it, only what a site of one
subtype deals (`from`), or everything the first time it is damaged each turn (`limit`).
Prevented damage is no damage, so it is never Lethal and triggers nothing. A card that names
a site subtype loads only if every site in the game lists its subtypes. A Ward or a second
kind of prevention on the same damage is refused as unsupported.

`{"op": "replace-damage", "recipients": "self", "from": {"element": "fire"}, "with": {"gain":
"power", "amount": 1, "duration": "this-turn"}}` gives the minion that power for each source of
fire damage, however much it would have dealt. Such damage is never dealt: no Lethal, nothing
that follows from being damaged, and a Ward stays unless other damage is left. The power counts
before deaths from the same moment, but not for a strike already being made. Damage is of an
element when the card dealing it has that element or threshold, or when the ability names it
(`"element"` on the step); who cast or carries the card doesn't matter, and an Avatar has no
element. Such a game loads only if every minion, Magic, artifact and Aura without a fire
threshold lists its `elements`, even as `[]`.

`{"op": "cannot", "act": "strike-back", "recipients": "self"}` leaves the source out of every
strike window of a fight it entered by being attacked or by defending. Its attacker still
strikes it. It strikes as usual when it attacks or intercepts, and in a fight an effect made.
The answer is read again at each window, so a source silenced between them strikes in the later one.

## Site Genesis programs

`genesisProgram` on a site runs when the site enters the realm, by being played or by replacing
Rubble. It must select a site: `{"kind": "site", "relation": "nearby"}`. The controller must
choose one, Rubble and the site itself included and empty squares not. An opponent's warded site
breaks its Ward and the program stops there.

After a site selection, `"area": "location"` means the surface of that site, so with
`"kind": "minion"` it finds every minion atop it, whoever controls it. Fixed `damage` to that
query is the only operation admitted so far. A site silenced as it enters does not trigger.

Site selection is refused everywhere else until each entry point settles it.

## Choosing and flooding a site

`choose-site` lets the controller pick a site as the ability resolves, Rubble included. It is a
choice, not a target, so Ward does not matter. `area` is `adjacent-to-source` (the source's own
site and those bordering it), `near-source-body-of-water` (the body of water the source is in,
and every site near it), `adjacent-rubble` (only Rubble) or `allied` (the controller's sites). With no legal site the later steps find nothing.

Magic can target a site instead: `"selection": {"kind": "site", "relation": "anywhere"}`, with
`"terrain": "water"` for water sites only, flooded sites and flooded Rubble included. The caster
must share a layer with the site: a caster underwater reaches water sites, one underground reaches
land, one in the void reaches none. An enemy site's Ward breaks and stops what the spell does
there; later steps such as a draw still happen. A `location` query is the site's surface.

`flood-site` makes the chosen site a water site in addition to what it was. The flood belongs to
that exact site or Rubble, moves with it and ends when it leaves. `this-turn` ends with the turn.
`until-used-again` ends when the same avatar floods another site, in the same event. Between a
flood and the Flood, Drought and Atlantean Fate effects, the newer one wins. The realm settles
before the next step.

`flood-sites` floods every matching site in one step, for a spell only and only until the turn
ends: `{"op": "flood-sites", "sites": {"query": {"area": "realm", "controller": "any",
"adjacentTo": "water"}}, "duration": "this-turn"}`. It takes every water site and every site
sharing an edge with one, Rubble included. The sites are read once, before any is flooded, so it
does not spread. Nothing is targeted, and a site that cannot be modified stays dry.

In a unit query `"area": "chosen-site"` covers every region of that site. `flood-site`
is admitted only in activated abilities; `choose-site` also in Magic and Genesis.

The `if` condition `{"site-chosen": true}` asks whether the last choice found a site.
`{"op": "sacrifice-site", "site": "chosen"}` (Magic only) buries it. `{"op": "play-top-site",
"site": "chosen"}` (Genesis only, last step) plays the top atlas card onto chosen Rubble.

## Small steps for single cards

- `{"op": "destroy-cards", "recipients": "target"}` destroys a chosen minion or artifact. With the
  query `{"area": "near-source", "kind": "artifact-or-disabled-minion"}` it takes them all at once.
- `{"op": "return-to-hand", "recipients": "chosen"}` (Genesis) returns a minion just chosen.
- `"disables": "until-your-next-turn"` on `damage` or `damage-grid` disables what was damaged in the
  same event, before deaths are named.
- `"range"` on `projectile` limits its flight in steps. `"area": "impact"` in a unit query is where
  the last shot hit.
- `"atSites"` on a `damage-grid` with the `shot-origin` anchor strikes every layer of those sites
  and nothing in the void; `"excludeCaster"` spares the caster.
- Minion facts: `outerbound` disables it while none of it is on an edge square; `rangedSteps` (2-5)
  is the printed reach of Ranged.

- `step` with `"within": "closer-to-source"` (activated or at the start of a turn, on a target) is the target's own step that
  leaves it closer to the source; `"adjacent-water-site"` (activated, on the source, last) goes to the
  surface of water beside it; `"onto-target"` (Magic aimed at a site) lets every minion beside that
  site step onto it together. Immobile and disabled units stay.
- A declared unit may be limited to `"controller": "enemy"`. `submerge` takes `"kind": "minion"`.
- The cost `{"cost": "banish-one-dead", "kind": "minion"}` banishes a named dead minion from either
  cemetery.
- Card facts: `mustBeCastAwayFromAllies`, `cannotBeTargetedByMagic`, and on Magic `alsoCastBy`, the
  subtypes whose minions may cast it as well.
- Minion facts: `connectsSides` joins the left and right edges for its own movement as
  `connectsTopBottom` joins top and bottom (both together also join opposite corners);
  `projectilesConnectTopBottom` does that for its projectiles alone, which end before they are back
  where they left; `untapsAtFirstDamageEachTurn` untaps it when it survives the first damage it is
  dealt in a turn. Prevented damage doesn't count, and damage dealt while it is silenced does.
- The static condition `source-attacking` holds from declaring an attack until its fight or strike
  is over. It is the only condition `prevent-damage` takes, without `from` or `limit`.
- The Aura effect `disableMinionsAndArtifactsAtopAffectedSites` reaches the surface only, Rubble
  included. The site fact `evensAffinity` (two elements) raises its controller's lower affinity of
  the two to the higher one, after everything else has been counted.
- `{"op":"suppress-sites","sites":"near-source|source|target","how":...,"duration":...}` in a
  minion's Genesis or end-of-turn program. `silenced` takes a site's abilities, and it keeps its
  mana and printed affinity; `silenced-without-affinity` takes the affinity too; `disabled` takes
  the mana as well. A site without affinity is land. The mark stays with that exact site or
  Rubble.
- The duration `while-source-in-realm`, for `suppress-sites` and `disable`, lasts while that exact
  source is in the realm, even silenced or disabled.
- `{"op":"cast-from-collection","card":"<id>","requires":{"affinity":"fire","atLeast":2}}` is a
  whole site Genesis program. Once the site has settled and nothing else waits, its controller may
  cast one such minion from their collection onto this site at its usual cost, or refuse. Without
  the card, the affinity or a legal cast, nothing is asked. `requires` is optional.
- `{"op":"pull-apart","rubbleDamage":1}` is the whole program of an activated ability of a unit. Its
  controller picks the square where a row or column opens, then the way its site goes. That site and
  every one behind it up to the void move one square, whoever has them; there has to be a site on the
  other side of the gap. Rubble fills the gap and damages each surface minion near it. It can't be
  used where nothing can move. The game stops if a site would come over something in the void.
- `{"op":"cast-marked-from-collection","subtype":"Beast"}` is a whole site Genesis program: the same
  offer for one minion of that subtype whose card has the fact `collectionMark`. Its cost and
  thresholds are met as usual. It arrives disabled until its caster's next turn, so its Genesis does
  not happen.
- `{"op":"roll-from-collection","card":"<id>"}` is the last step of a Trap and needs a
  `choose-direction` before it. It puts that rolling artifact from the collection on the site and
  rolls it as far as it goes, damaging every unit it passes. Without the card nothing happens.
- `{"op":"reactivate-genesis","subtype":"Desert"}` is a whole site Genesis program: the Genesis of
  each other nearby site of that subtype its controller has happens again, in the order they
  choose. Every site in the game must list its subtypes, and such a Genesis must be a program.
- The minion fact `turnsFromHand`, such as `{"subtypes":["Mortal"],"thresholds":{...}}`: in the main
  phase its player may turn a minion of one of those subtypes into it from the hand, whoever has it,
  for the difference of the two mana costs, or nothing when the other costs more. The realm object
  goes on, untapped: its identity, damage, controller, marks and what it carries stay. Nothing is
  cast or enters. The old card is banished.
- The minion fact `disablesRestingMinionsHereAndAhead`: every other minion at rest on its location or
  the next one forward is disabled, allies too. Entering, moving, being moved, casting, defending,
  intercepting and using an ability end a minion's rest until all of it is resolved, so a minion
  summoned there still gets its Genesis. Of two that face each other the one not at rest wins and
  keeps winning; if both are at rest the one that arrived first does (`src/game/gaze.rs`).
- The minion fact `excessAttackDamageHitsSite`: when its attack strikes minions, what it deals each
  beyond the damage that kills it goes to the site it is on, so that site's controller loses life.
  Nothing is left over from an Avatar.
- The minion fact `sealsRealmEdges`: while it is in the realm with its abilities nothing joins or
  crosses the realm's edges, and `shift-rows` moves no site.
- `disable` with `"swallows":true`, one target and `while-source-in-realm`: the source also carries the
  minion, on its own square and level. It stays in the realm, untaps and can be attacked, and nobody
  can push, pull, burrow or drop it. A teleport frees it, and then it isn't disabled. It is free when
  the source leaves the realm, not when that is silenced. Large minions and ones that can't be
  disabled stop the game.
- `{"op":"shield-nearby"}` is a whole site Genesis program: until its controller's next turn their
  units near the site, whoever they are at the time, are affected only by units. Magic, Auras, loose
  artifacts and sites deal them no damage, don't move, disable, tap or destroy them and give them
  nothing. They can't be targets, though a choice that isn't a target may fall on them. They go along with a site that moves, and a carried artifact
  keeps working. The minion fact `nearbyAlliesUnaffectedBySites` does the same against sites alone for
  the minion, its nearby allies and its Avatar, as long as it has its abilities. Loading refuses an
  older fact that would reach past a shield (`src/game/shield.rs` lists those that fit).
- `{"op":"use-trap-again","discount":1}` is a whole site Genesis program. Once the site has
  settled, its controller may activate one Trap that lies face up on a bordering site, whoever
  controls that site, or refuse. It costs that much less mana, its affinity is still needed, and the
  player who uses it is its controller while it resolves.
- The Aura fact `atEndOfEachTurnScorchThenMoveWest: [20, 1]`: at the end of every turn, minions on
  the surface in its squares take the first amount and every other surface minion the second, all at
  once. Then it moves one column west, or is dispelled when it can't.
- The site fact `disabledHereUntilLeaving`: whatever disables a minion here lasts until the minion
  leaves the site, neither longer nor shorter. If the site loses the ability first, what should
  already have run out ends then.
- The artifact fact `surfacedSacrificeToDraw` (a count): when its bearer comes up to the surface,
  the bearer's controller sacrifices it at once and draws that many cards.
- `{"op":"raise-damage-nearby","amount":1}` is a whole site Genesis program: for this turn, each
  damage dealt to a unit nearby that place is raised before anything prevents it.
- `{"op":"draw-or-play-site"}` ends a minion's Genesis: the controller draws a site or plays one
  from hand without tapping their Avatar, whichever can be done.
- `"atLeavesSiteDamageEachUnitThere": 2` on a minion: each step off a site damages every unit
  still there, on every layer, before the next step.
- `{"op":"draw-held-spell"}` in a minion's Genesis: the source draws its controller's top spell.
  It waits outside the hand, only that minion may cast it, and it is buried when the minion leaves.
  A cast that stops for another answer is refused.
- `"cannotBeDisabled": true` and `"cannotBeForciblyMoved": true` last while the minion isn't
  silenced. Its own steps, also those an effect tells it to take, still move it.
- `"alsoArtifact": true` makes a minion an artifact too, for `minion-or-artifact`,
  `artifact-or-disabled-minion` and Auras that silence artifacts. A manifest that also has an old
  fixed artifact Magic is refused.
- `{"op":"replace-sites","sites":"column-forward"}` in a Magic: from the caster's back row
  forward in its column, each site is banished and the top of its controller's atlas is played in
  its place. That Genesis, its questions included, is done before the next site goes.
  A site that can't be moved, destroyed or modified stays.
- `"oneSided": true` on a `damage-grid` from the shot's origin allows squares that differ left
  and right. They turn with the direction and are never mirrored.

## Pulling units

`{"op": "pull", "recipients": …, "toward": "source" | "target", "through": "region"}` moves every
recipient one square up, down, left or right, closer to one site. Everyone moves together from where
they stood, and triggers and settling follow afterwards. It is forced: Immobile and disabled units
move too, nobody changes layer or enters the void, and nobody attacks or defends because of it. A
site that keeps a unit out, such as one that blocks ground minions while occupied, also stops the
pull. A unit already there stays.

The ability's controller picks the square a large unit is pulled by and breaks ties between equally
close squares. Only different results are asked about, and every choice comes before the first move.

For recipients found with `source-body-of-water`, the way leads through that water. Where the
straight way and the connected way differ, the rules are not settled and the game stops as
unsupported instead of skipping the pull. For a chosen target in an open layer, an equally short
way across a square with no site is ignored (a provisional reading). `target` needs a site selection and Magic; an enemy Ward
on the site stops the pull and later steps still happen. `source` is refused everywhere until sites
can trigger at the start of a turn.

## Entering a corner

`"atEntersPlaceProgram": {"who": "self", "place": "corner", "limit": "first-per-place", "program":
…}` on a minion triggers when it enters a corner of the realm, once for each corner, declined or
not. Only draws, optionally behind `may`, are accepted so far.

A one-square minion with Burrowing may instead have `"atEntersPlaceProgram": {"who": "enemy",
"place": "own-site-nearby", "limit": "every-time", "program": {"effects": [{"op": "may", "then": 1},
{"op": "emerge"}]}}`. While it is underground and an enemy unit, an Avatar too, enters the surface of
a site near it that its controller controls, by a move or a summon, it may come up there if that is
a land site. A minion's walk waits for the answer at each step. An Avatar's whole move counts as one
step, and the place is picked when it passed several.

Being summoned, walking, a step, a pull and a teleport all enter the squares the unit did not cover
before. Another layer of the same square is not a new place. The trigger resolves once the step has
settled: before the next step, before an attack or defence opens, and before the next operation of
a program that moved it. A walk that owes one waits in the movement phase. If something else then
moves the unit, the rest of the walk is lost and it attacks from where it stands.

An Aura can carry one fixed form: `"who": "minion"`, `"place": "affected-water-site"`, `"limit":
"every-time"`, with the program `submerge` of `"entered"` and then `return-source-to-hand`. It sees any
minion, whoever controls it, enter a water site it covers. `"entered"` targets nothing. The Aura
returns to its owner's hand even if the minion could not be submerged. A site, a flood or the Aura
itself arriving is no entry, and neither is a layer change. A large minion that enters several of its
waters at once enters once. The game stops as unsupported when one Aura sees two minions enter at the
same moment, when a flying site carries a minion under it, when a minion that floods or dries its own
site enters its area, when the trigger waits for a player in the middle of a drag, and when it would
share a moment with a Genesis that is not a program.

A minion with a Genesis of its own can't carry one yet, because the two triggers could not be told
apart when ordered. Deathrites of the same step resolve first.

The game stops as unsupported where no moment or rule exists yet: a strike that directly follows
the move, a corner on the way of a two-step spell, a site that carries the unit into a corner, two
corners at once, and a corner entered again after the minion had no abilities there or had left the
realm. `game/entering.rs` is the one place every move of a minion reports to.

## One step inside a body of water

`{"op": "step", "recipients": "target", "within": "body-of-water", "layer": "same" | "any"}` is the
only operation of a site's Genesis with the selection `{"kind": "unit", "relation":
"source-body-of-water"}`: any unit of either player, on the surface or underwater, in the water the
site is in. While it resolves, the site's controller picks one real step the unit can take itself,
with its own abilities and limits, that keeps all of it inside that water. An Immobile or disabled
unit is a legal target and stays. When a step exists it must be taken; when only one exists, nothing
is asked. Nobody attacks or defends because of it. A large unit partly on land stops the game as
unsupported.

`layer` has no default. `same` keeps the unit on its layer; `any` also lets it dive or surface with
its own ability. Which one a printed card means may be unsettled; a game that relies on an
unsettled reading stays unranked and off master.

## Submerging minions and artifacts

`{"op": "submerge", "recipients": ...}` moves cards from the surface of water sites to underwater,
all at once, before any death is checked. Recipients are minions and artifacts together, which is
not a unit query because artifacts are not units:

- `"target"`, after the selection `{"kind": "minion-or-artifact", "relation": "anywhere"}` (Magic
  only) or a minion selection. A carried artifact is a target of its own; its bearer's Ward and
  Stealth do not cover it. No other operation accepts a `minion-or-artifact` target.
- `{"query": {"area": "realm", "kind": "minion-or-artifact"}}` for everything over water, or
  `"area": "location"` for the declared location or site. A group is not targeted, so Ward and
  Stealth on its cards do not matter.

Avatars, cards that are not on the surface, cards on land and large minions partly on land stay.
A minion takes what it carries along. An artifact that sinks without its bearer is dropped. A
minion that cannot live underwater then dies, which is not damage. Deathrites may not submerge.

## Surfacing

`{"op": "surface", "recipients": "source"}` in an activated ability brings its own minion up from
under water, with what it carries. All of the minion must be under water sites; anywhere else the
step does nothing and the cost is not returned. It does not enter the sites again, so nothing that
stops or answers entering applies. Surfacing itself does not end Stealth; the ability does once it
has resolved, like any other, and a strike does at once. The minion may die as it surfaces, so apart
from its own strike no later step may be measured from it.

`{"op": "if", "condition": {"source-surfaced": true}, "then": 1}` asks whether that step moved the
minion. The answer is kept from the moment it moved, whatever the realm settling afterwards does to
the minion. A `strike` by a source that is gone or disabled by then does nothing.

`"die": 6` on a `strike` rolls a die as it happens and uses the result in place of the striker's
power; bonuses to the strike still add to it. With an effect that lets a player choose between
random outcomes the game stops.

## Playing a site

`"playProgram": {"allow": [{"at": "realm-corner"}]}` on a site lets that card also be played at
an empty corner of the realm (void or Rubble). While the Avatar stands in the void this does
not apply, because its first site must go under it. It is read from the card in
hand, so it is not a continuous effect of a site in the realm.

## Rules update of 2026-10-12

Mana availability, Silence, Stealth, Ward and Lance changed. Build or lift those
primitives against the current rulebook and correct the old expectations, instead
of carrying the old proofs forward.

## Leaving out the caster

A unit query in a Magic `effectProgram` may set `"excludeCaster": true`. It leaves out the
unit that cast the Magic, by identity: another unit on the same square still matches, and a
caster that left the realm and came back is a different unit. It works for recipients, bound
sets, counts and conditions. Entries without a spellcaster refuse it, as does a query that
also sets `excludeSource`. The default is false and is omitted from the manifest.

## Locations near the caster or an ally

A Magic location selection with `"relation": "nearby"` may add
`"orNear": {"kind": "minion", "controller": "allied", "subtype": "Dragon"}`.
It reaches locations in the caster's region near either the caster or the whole
footprint of a matching minion in that region, controlled by the spell's controller.
Tokens, silenced minions and disabled minions count. Every reachable minion definition,
including opposing cards and referenced tokens, must supply a subtype list (empty is
valid); legacy flags are insufficient. Unknown subtype membership is an error.

Each location is offered once in square order; the action records no anchor.
At resolution, any currently qualifying anchor suffices, including a replacement.
This replacement/recheck interpretation is inferred, not settled by text. Losing all
reach invalidates the location. Caster departure stops the spell; caster movement
remains unsupported. A caster controller change is unsupported only for `orNear`.
Existing location identity and Ward handling apply.

The filter has exactly the three required fields above. Null, arrays, other kinds or
controllers, other relations, unit/site selections and all non-Magic entries refuse it.
An Avatar anchor cannot be expressed yet: data needing one must be refused, not narrowed
to minions. Omitting `orNear` preserves existing program bytes and manifest identities.
`excludeCaster` remains an independent recipient-query option and may be combined with it.

## Drawing several cards from either deck

`{"op":"draw-card","count":2}` first asks how many come from each deck, before any card is
seen. The split is public and may name an empty deck, whose draw then loses the game as usual.
Two separate `draw-card` steps are a different card: the first is seen before the second is
chosen. In a mixed split the player picks the order card by card, which is provisional.

## Sites next to water

`SiteDestinationQuery` can express `"adjacentTo": "water"`: current water sites and
sites sharing an edge with them, including Rubble on either side. It reads current
terrain once without spreading through matched land. Water ownership does not limit
the neighbour check; the query's area and controller still limit its results. The same
filter serves realm, near-avatar and near-source queries; near-source counts still skip
Rubble as a match, though it can be the water next to one. No operation admits this
filter yet; token destinations, counted amounts and continuous counts all refuse it
at load. A later operation will be its first user. Omitting it preserves existing
query bytes and identities. Only the word `water` is valid; null and unknown fields
are refused.

### Traps

`trap: true` on a site, with one element and an `activatedProgram` whose limit is `once-per-game`,
makes a Trap. It enters face down. Until it is sprung it passes for an Ordinary site of its element
with no ability: it is neither Unique nor silenced by what silences other than Ordinary sites. The
other player's view shows `cardId: "trap"` and `faceDown: true`; the event log and the replay keep
the real name, so neither may be shown to that player as it is. Springing is the activation itself.
It costs mana at most, may need affinity, and the site lies face up from then on with the ability
used up.

A site has a surface and a level below it, and a Trap reaches both. Three relations say so, and only
a site's own ability may use them: `adjacent-sites` (its own site and those bordering it),
`bordering-sites` (without its own, only for a declared location) and `source-site` (only its own).
None of them reaches the void. A `unit` selection with `disabled: true` may add `orImmobile: true`,
for a minion held by its own Immobile or by an area.

A Trap's program may choose a site, a unit or a direction, deal a fixed amount of damage, shoot,
destroy, tap, skip the next untap, and use the three moves below. Every other step stays refused until it has been worked out with a site as its source.

Three moves belong to a site's own ability:

- `{"op": "throw", "recipients": "chosen", "site": "chosen"}` puts the chosen unit on the chosen
  site. It is forced, needs no free way, and the unit enters the site. Only a power limit or what
  holds the unit fast stops it. A large unit that could land in several ways stops the game.
- `{"op": "swap-sites", "site": "chosen"}` lets the source's site and the chosen one change places,
  Rubble included. One-square cards on, above and below them go along and enter nothing; large units
  and Auras over several squares stay. Nothing happens when either site cannot be moved.
- `{"op": "carry-forward", "disables": "until-your-next-turn"}` goes forward from the source's own
  square as its controller sees it, one site at a time, and takes every surface unit it meets along
  until the void or the edge. Each square is entered. A unit that cannot go on stays there. `disables`
  is optional and holds every minion it met.

Three moves belong to a Magic:

- `{"op": "shift-rows"}` after `{"op": "choose-direction", "lengthways": true}` (north or south only)
  moves every site one row, Rubble included, and the last row around to the other side. One-square
  cards go along; large units and Auras over several squares stay. What is in the void stays, and the
  game stops if a site would come over it or if a site can't be moved.
- `{"op": "snowfall", "amount": 3, "disables": "until-your-next-turn"}`: the controller picks any
  number of their sites, at most one in each unbroken column and only where a site lies ahead. Snow carries
  surface units forward from each as `carry-forward` does. Once all of it has stopped, every surface
  unit where it stopped takes the damage and is disabled.
- `{"op": "snowball"}` after `choose-direction`: a piercing projectile from the caster that takes
  every other unit it meets, Stealth or not, along to where it stops, and deals each as much damage as there are
  units gathered. It does nothing when it can't leave the caster's square.

`choose-direction` may say `another: true`, which leaves out the directions the program already used.
`choose-site` may use `bordering-source` and `near-source`.

### One unit that is pushed, slides, or strikes its own site

- `{"op": "push", "recipients": "chosen"}`, for a site's own ability, forces the chosen unit one
  square in a direction picked as it resolves. It keeps its layer and never goes into the void. With
  `choose-unit`'s relation `source-rivers` it reaches units at the `isRiver` sites joined edge to
  edge with the source's own, whoever controls them, at every level.
- `{"op": "slide", "recipients": "chosen"}`, for a Magic, forces the chosen unit in the direction of
  an earlier `choose-direction`, entering each square, until the next one has no place in its layer.
  `choose-unit` with `alliedOnly` may add `orDisabledEnemy`.
- `{"op": "strike-own-site", "striker": "chosen"}`, for a Magic, has the chosen unit strike the site
  it is at, from above or below. That site's controller loses the life, even the caster. Nothing
  happens without a site or when the unit can't strike. The cohort area `others-near-chosen` is then
  every other unit at the sites near it, its own included, at every level.

- `{"op": "fire-trail", "recipients": "chosen", "amount": 2}`, for a Magic, lasts until the turn
  ends. When the chosen unit, an Avatar too, has finished a move of any kind, the spell deals that
  damage once to every unit at the locations the move left, all at once and before any attack. A
  unit that dies on the way still burns what it left. Two such spells burn separately.

### A minion that covers the whole edge

`occupiesOuterSquares`, alone beside the minion's stats and types, makes it cover all 14 outer
squares at once. It is cast there when its player could cast a minion at one of them, survives there
without sites, and never moves, but it attacks and defends wherever it stands. Nothing disables or
silences it, gives it marks or abilities, or changes its power; it can be damaged, destroyed, tapped
and taken over.

### Protection, and an ability in the cemetery

`grant` may give `takes-no-damage` (`this-turn` or `until-your-next-turn`) and `cannot-be-disabled`
(only `no-end`: as long as the minion is in the realm, and not while it is silenced). The first is no
ability of the minion, so a disabled minion keeps it. Both need a minion-only recipient.

The cost `{"cost": "banish-self-from-cemetery"}`, alone or with mana, makes a minion's
`activatedProgram` work only from its owner's cemetery, on that player's turn. Such a program may
choose a unit anywhere, give it Stealth and use `grant` on it.

### An area put in a new order

`{"op": "rearrange-area"}`, for a Magic, lets the controller pick a two-by-two area (by its first
corner) and then, square by square, which of its sites goes there. Squares without a site and sites
that can't be moved stay. One-square cards go along and enter nothing; large units and large Auras
stay. `{"op": "burrow-area"}` then burrows every minion and artifact atop that area, where it can.

### Auras that act as a turn starts

- `shelterAffectedSitesUntilControllerTurn`: the sites it covers and the units atop them can't be
  attacked or intercepted, whoever they belong to. It destroys itself when its controller's turn
  starts. A large unit partly on such a site is covered too.
- `atStartOfControllerTurnErupt: [5, 3, 1]`: on one site. It deals those amounts at once to every
  unit at its own site, beside it and at the corners, at every level, and then destroys its site,
  itself and every minion, artifact and Aura there.

The static condition `cemetery-has-site-or-bear` reads the cemetery of the source's controller all the
time. `isBear` on a minion and `isRiver` on a site come from the card's name.

### A wave, and giving up the source's own site

`choose-direction` may say `sideways: true`: only left and right are offered. A Magic's
`{"op": "damage-wave", "amounts": [7, 5]}` then starts at the edge the direction leaves and deals
each amount to every unit atop a site in that column, all at once; later columns take none. The
caster is not spared, and a unit in two columns is damaged in each.

`{"op": "sacrifice-site", "site": "source"}` is for a minion's Genesis and gives up the site it is at,
when its controller controls that. The condition `{"site-sacrificed": true}` asks whether it did. A
`damage-grid` with the anchor `source` spreads from the source and spares it; it is the only grid an
`if` may guard.

### Sites at the start and end of a turn

A site may have `atStartOfControllerTurnProgram`, which may only `pull` toward the source, with a
`may` before it or not, and `atEndOfControllerTurnProgram`, which may only `submerge` what is at the
card area `source-site`, with an `if` before it or not. Both join the batch its controller orders, and
a silenced site triggers nothing. The condition
`{"total-power": {"query": ..., "atLeast": 5}}` adds up the current power of the minions that match,
as the step runs.

## The collection

A deck may list `collection`: up to ten nontoken spells that start outside the game. Nothing draws
or shuffles them. Their owner sees them and the opponent sees how many are left. Only the site
operations above and an artifact's `sacrificeToCastOrdinaryFromCollection` reach them: in their own
main phase the bearer's controller gives up the carried artifact, and the bearer casts one spell
marked `ordinary` (an artifact with `rarity: "ordinary"`), Spellcaster or not, at its usual cost.
The artifact is offered only while there is such a cast. A second offer while one is open, or an
offer on the opponent's turn, stops the game as unsupported.

## Casting an Artifact underwater

`"castEntry":{"region":"underwater","site":"controlled-water","chosenBy":"opponent"}` on an
Artifact: when it is cast, and only then, it enters loose and underwater at a water site its
caster controls. The opponent picks the site as the card is cast, before the cost is paid.
Flooded and occupied sites count; without a controlled water site the card cannot be cast.

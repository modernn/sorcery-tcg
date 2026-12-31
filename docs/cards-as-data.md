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

## Activated abilities

`activatedProgram` on a minion lists a `cost` (tap the minion, pay mana), an optional
`once-per-turn` limit, and the `program` it runs. Its controller may use it on their own
turn while nothing else is waiting. Only a tap cost waits for summoning sickness, and
Charge lifts that. The minion's Stealth ends once the whole ability has resolved, or as
soon as it damages something, even if all of that damage is prevented.

An ability with neither a cost nor a limit is refused at load, and so is one that may give
its own minion Stealth, because the rules do not say whether the minion would keep it. If
the source leaves partway through, the remaining steps still happen, but the engine reports
an unsupported mechanic for a step that needs the source's location.

## Rules update of 2026-10-12

Mana availability, Silence, Stealth, Ward and Lance changed. Build or lift those
primitives against the current rulebook and correct the old expectations, instead
of carrying the old proofs forward.

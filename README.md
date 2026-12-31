# Sorcery Simulator

A private local Rust simulation lab: deterministic self-play, paired deck experiments,
checkpoint search, and replay. TypeScript handles local data ingestion and the browser.
Results are **experimental and unranked**. Supported scenarios do not establish complete
Sorcery rules coverage or competitive deck strength.

## Current work

Cards are private data composed from shared primitives; the engine work is the
primitive backlog. See [cards as data](docs/cards-as-data.md). The older
[binding and validation loop](docs/shared-rule-behaviors.md) and its counts are
history. Source review, format legality and competitive strength remain separate
from engine support.

[TypeSafe Jev](docs/agent-evaluation.md) is an optional diagnostic and proposal resource.
Use the existing synthetic adapters and locally configured credentials when helpful.
The Rust engine still owns legality, checkpoint execution, and replay.

## Run it

Use Rust 1.97+, Node 24.19.0 and pnpm 11.22.0. The authority collector tests also require
PowerShell 7 (`pwsh` on PATH). No container or API key is needed.

```sh
pnpm install --frozen-lockfile
pnpm game:demo
pnpm play
```

The browser is at `http://127.0.0.1:4174`. It uses locally bound real-card presets when
available, otherwise the synthetic demo. It is optional for simulation.

## Let an LLM compare deck variants

The command interface is local JSON over stdin/stdout. No model is required by the
engine. An LLM can prepare candidate compositions, invoke the command, inspect results,
and retain a separate seed set for its final comparison.

```sh
mkdir -p .local/experiments
pnpm --silent game:experiment-example > .local/experiments/request.json
pnpm --silent game:experiment < .local/experiments/request.json > .local/experiments/result.json
```

Edit only `candidate` and `opponent` deck compositions to try variations. The validated
`baseManifest` supplies immutable card facts. Deck zones accept either card-ID arrays or
`[{"cardId":"…","copies":4}]`. The engine prunes unused definitions, retains required
tokens, validates the new game, binds policies, and runs both seat orientations per seed.
Decks must differ. Use `game:demo` or `game:batch` for mirror self-play.

Requests contain `schemaVersion: 1`, `baseManifest`, `candidate`, `opponent`, `seeds`,
`workers`, and optionally `artifactsDir` for synthetic runs. They use policy behavior v2
by default; set `policyBehaviorVersion: 3` explicitly to opt into the movement-progress
selector. Start with one worker and
one seed; the limits are 128 seeds, eight workers, and 16 MiB input. Identical inputs
produce identical reports regardless of worker count. Read `limitations` and deck
`diagnostics`: engine support and Constructed legality are distinct.

Results include stable experiment/deck/policy IDs, wins/draws/losses by deck and physical
seat, each game's hashes, replay verification, and explicit eligibility. A small sample
is a smoke test, not a statistical claim. The baseline policy favors sites and minions;
it does not use every supported spell or activated ability effectively.

For the existing private real-card presets:

```sh
pnpm game:experiment-private --output-id first-experiment
pnpm --silent game:experiment < .local/authority/experiments/first-experiment.json \
  > .local/authority/experiments/first-result.json
```

`--preset` selects one of the local lesson/starter presets. Only cards already bound in
that preset's manifest can be used. Starter presets initially contain identical decks;
change one composition before running a paired experiment. Arbitrary imported cards with unbound printed rules
are rejected; their abilities are never silently removed. Private experiment inputs,
results, and checkpoints must remain beneath `.local/authority/`. Private experiment
artifact-directory writes are disabled; use the local session protocol for checkpoints.

### Build decks across presets

The private corpus contains all 1,100 unique card names returned by the official API
in the 2026-09-26 completeness check. Identity coverage is separate from gameplay
support. Source-checked scenarios and reviewed local bindings supply the admitted
pool. The [full-corpus engine review](docs/engine-redesign.md) identifies shared-rule
gaps even in some admitted bindings, so admission is not complete rules certification.
Export a fresh private catalog to discover those cards, their exact facts,
rarity, printed rules, source/fact hashes, and the scenarios supplying each binding:

```sh
pnpm game:experiment-private --catalog --output-id bound-cards
```

Read `.local/authority/experiments/bound-cards.catalog.json`. Cards without bindings have
`engineSupported: false` and `reason: "no-reviewed-binding"`; being in the source corpus
does not make a card playable. The catalog also includes the local Constructed format.

Create `.local/authority/experiments/decks.json` with `schemaVersion: 1`, `candidate`,
`opponent`, `seeds`, and `workers`. Decks have the same avatar/atlas/spellbook shape used
above; counted and expanded zones are accepted. You can start by copying an existing
experiment request and removing `baseManifest`. Select card IDs from any supported
binding, then prepare and run:

```sh
pnpm game:experiment-private --decks experiments/decks.json --output-id custom-decks
pnpm --silent game:experiment < .local/authority/experiments/custom-decks.json \
  > .local/authority/experiments/custom-result.json
```

`--decks` is relative to `.local/authority/` and accepts at most 1 MiB. Only deck
composition, seeds, and worker count may be supplied: facts come from source-checked
scenarios and the fixed private `bindings/reviewed.json` file. That file contains exact
source hashes, complete reviewed facts, and proof references; it does not accept code.
Changing source stats, omitting review, conflicting bindings, and unsupported cards fail closed. Required
tokens are retained, and Rust validates the manifest before it is written. This does not
prove Constructed legality or improve the baseline policy. Generated files are private,
created with owner-only permissions, and never overwrite an existing file.

See [shared rule behaviors](docs/shared-rule-behaviors.md) for the implementation and
deck-variation cycle. Review references record evidence; they do not grant ranked
eligibility or establish that every card interaction has been verified.

### Play the starter decks against each other

```sh
pnpm game:starter-gauntlet --seeds 20
```

Every pairing of the four Beta starter decks is played from both seats, using the exact
printed lists in `src/commands/starter-deck-presets.ts`. A deck with an unbound card is
reported as blocked, with that card named, and is never played without it. A game that
exercises an unsupported rule stops and is listed with its cause and seed. `--decks`
selects decks (Frost Mage and Lavamancer are listed too), `--policy 3` uses the
movement-progress player, `--player coverage` plays to use every card and lists any it never
played (the default player casts almost no spells), `--pieces` names a private JSON map of card to missing engine
pieces, `--batch-minutes` limits how long one batch may take (60 by default), and `--output-id` saves
the report under `.local/authority/reports/`.

`--converted` names a private file from the card converter and plays its cards on top of the
reviewed ones. Nobody has compared those cards with their text yet, so the report then says
`cardData: includes-unreviewed-cards` and lists them for each deck. A card the converter refused doesn't load, even if it has an older
reviewed entry. `--keep-reviewed "Card Name"` (repeatable) plays that older entry on purpose, and
the report lists it under `refusedButKept`. A card the file doesn't mention keeps its reviewed
entry and is listed under `notInConvertedFile`, which should be empty for a deck the file covers.
Printed facts are still compared with the card snapshot. `--allow-printed-difference "Card Name"`
(repeatable) accepts another attack, defense or mana cost for a card whose newer printing the snapshot
doesn't have yet. `printedDifferences` lists each such field, and any subtype, element or
artifact rarity a card adds.

`--stand-ins` lets a blocked deck play before its last cards work. Each missing card is replaced by extra
copies of other cards from the same deck, and the deck is then called `beta-water-test`, for example. These
are not the real decks: the report says so, lists every swap under `standIns`, and never has `passed: true`.
Use such games only to find bugs in the cards that are present.

The report's `passed` is true only when all of these hold:

- every deck is the real one, with no stand-ins;
- no pairing is blocked, so every card in every selected deck has a binding and the cards fit together;
- every scheduled game finished with a win or draw, with no stop of any kind;
- every finished game replayed identically (a replay mismatch is a stop);
- no batch failed for a reason that did not come back when its games were played again (`batchFailures`);
- with `--player coverage`, every spell and site in each deck was played at least once.

Passing means the decks can be played to the end. It does not prove that each card's effect is
right, and win counts are not deck strength.

### CPU worker budget

Batch and experiment interfaces accept 1–64 native Rust workers, bounded by the
number of jobs. The batch default uses available logical CPUs. In deck experiment
JSON, set `workers` explicitly; run both seats over enough seeds to supply each worker.
Independent jobs retain their seed and output order across worker counts. Search
within one position and policy-training loops are still serial.

Measure this machine before choosing a large run:

```sh
CARGO_BUILD_JOBS=2 cargo run --release --locked -p sorcery-engine \
  --bin engine-benchmark -- --worker-scaling
```

The benchmark compares 1/2/4/8/16/24 workers over the same 48 synthetic games, with
warmups, three samples, and an identical-result hash check. It reports median games
per second. The best worker count depends on game length, CPU contention, and memory;
swap capacity alone is not a throughput estimate.

To isolate manifest admission and immutable-rule compilation from full games:

```sh
BENCHMARK_SETUP_SAMPLES=5 CARGO_BUILD_JOBS=2 cargo run --release --locked \
  -p sorcery-engine --bin engine-benchmark -- --setup-scaling
```

This compares 14 and 802 referenced synthetic definitions over three seeds, reports
per-manifest constructor times, and checks identical four-job results with one and
two workers. It measures setup separately so additional caching can be judged against
its contribution to total game time.

## Search, checkpoint, and replay

The repository's [Sorcery playtesting skill](skills/sorcery-playtest/SKILL.md) records
the reproducible testing workflow and how to keep tactical claims separate from
mechanic coverage. It does not yet claim expert playing strength.

`pnpm --silent game:session` starts the existing persistent Rust JSON-lines service.
Every request has `schemaVersion: 1`, a numeric `id`, a `method`, and `params`.

```json
{"schemaVersion":1,"id":1,"method":"new","params":{"manifestJson":"<canonical manifest JSON>"}}
{"schemaVersion":1,"id":2,"method":"legalActions","params":{"seat":"north"}}
{"schemaVersion":1,"id":3,"method":"runCounterfactual","params":{"maxContinuationDecisions":4,"workers":4}}
{"schemaVersion":1,"id":4,"method":"runNoveltyFrontierSearch","params":{"maxActions":4,"maxBranches":2}}
{"schemaVersion":1,"id":5,"method":"checkpoint","params":{}}
{"schemaVersion":1,"id":6,"method":"verifyReplay","params":{}}
```

Send one JSON object per line and read the matching response ID. `new` takes the
serialized `baseManifest` from an experiment request. `step` accepts only an issued
`actionId`, `stateVersion`, and `seat`. `observe` gives that seat's redacted observation;
`selectPolicyAction` supplies a deterministic baseline action. `resume` takes
`{ "checkpoint": <checkpoint object> }`. Search does not mutate its root; unfinished
branches are horizons, not wins. `exportGameRecord` requires a finished game.
For reproducible checkpoint replay, preserve the exact manifest and frozen runtime
identity alongside the checkpoint. The thin client can launch a preserved executable
with `RustSessionClient.start({ executablePath, expectedSha256 })`; its default Cargo
launch is for development. Raw checkpoint `resume` recomputes history under the
selected runtime. A matching `expectedSessionHash` can coexist with changed derived
views or legal actions after an engine correction, so it does not establish
compatibility across builds. Preserve the originating runtime for historical replay;
cross-build checkpoint migration requires a separately reviewed compatibility contract.
Counterfactual search accepts an optional `workers` budget from 1 through 8 and
defaults to serial execution. The counterfactual search owns that inner budget;
callers already running an outer batch worker must pass `workers: 1` to avoid nested
thread pools. Parallel admission serializes the complete session clone (including
the rejected-attempt journal), applies a conservative 2x capacity/transient allowance,
and multiplies by continuation steps and effective workers (`min(requested, root actions)`).
Roots with zero or one action stay serial; over-budget estimates also fall back
to serial execution instead of changing search success. Complete serialized
reports remain byte-identical across worker counts.

Measure counterfactual scaling and peak resident memory with:

```sh
CARGO_BUILD_JOBS=2 cargo run --release --locked -p sorcery-engine \
  --bin engine-benchmark -- --search-scaling
```

The benchmark compares 1/2/4/8 workers over five seed-31 searches, fails on any
complete-report byte difference, and records the process peak RSS.

For synthetic disk replay:

```sh
pnpm game:engine demo 31 .local/experiments/replay-31
pnpm game:engine replay .local/experiments/replay-31
pnpm game:engine replay-steps .local/experiments/replay-31
```

## Verify

```sh
pnpm verify:all
pnpm game:selfplay-acceptance
pnpm game:selfplay-soak
```

`verify:all` runs locked Rust format/check/Clippy/tests with two build/test threads,
then TypeScript typecheck/lint/tests. Tests need child processes and local loopback ports.
When `/tmp` is backed by RAM, keep Cargo targets on disk and use a disk-backed
temporary directory for full verification:

```sh
mkdir -p .local/recovery/test-tmp
TMPDIR="$PWD/.local/recovery/test-tmp" pnpm verify:all
```

Check available RAM and temporary storage before running parallel build lanes. A full
integration-test build can fill a small temporary filesystem even with spare swap.
The acceptance and soak commands are bounded synthetic campaign contracts; they do not
prove real-deck strategic strength. Private release verification is separate and requires
the historical ignored inputs described in the authority policy.

See [shared rule behaviors](docs/shared-rule-behaviors.md) for active implementation
and validation work, and [the private authority policy](docs/external-reuse-policy.md)
for data handling. The [release assessment](docs/local-release.md), phase roadmap,
and overnight handoff preserve historical evidence; their counts and task order are
not the current queue.

# Sorcery Simulator

## Product constraints

- Build the authoritative engine, simulator, deterministic agents, checkpoints, search, and replay in Rust. Keep TypeScript only as a thin boundary for authority ingestion, the server, and browser UI where useful.
- Do not maintain two permanent legality engines. Delete the superseded TypeScript implementation after parity and cutover.
- The official Sorcery Codex is primary for shared rules; retain exact entry/subentry IDs, URLs, and snapshot identity. Complete official card text, characteristics, updates, and card-specific rulings supply each binding. Follow [authority precedence](docs/authority-precedence.md); never tune balance by changing a real rule.
- The engine owns state and enumerates legal actions; clients and models may not submit arbitrary mutations.
- A run manifest plus seed must reproduce byte-identical deterministic-agent events.
- Unsupported exercised mechanics invalidate ranked results instead of becoming silent no-ops.
- Keep rule enforcement readable: cards are data over shared primitives, primitives route through shared rule helpers, there are no card-name branches, and each primitive has one direct scenario proof.
- Build scenario search from deterministic checkpoint branches and engine-issued legal actions. LLMs may explain results or compete optionally, but may not define legality or be required for rollouts.

## Privacy and reuse boundary

- Keep official source bytes, locks, normalized snapshots, and built authority revisions under the ignored `.local/authority/` boundary. Never commit, package, share, host, upload, or redistribute them.
- Do not acquire official artwork. Later UI work may use only original/project-owned presentation art or user-supplied private local images.
- Treat external simulator code and data as behavioral reference unless its license and attribution obligations are explicitly accepted.
- Follow [the external reuse policy](docs/external-reuse-policy.md) for the complete boundary and permission trigger.

## Cards as data

Follow [cards as data](docs/cards-as-data.md). It replaces the per-card admission loop; the older batch loop, receipts and tracker statuses are history, not a queue.

- The unit of engine work is a primitive, never a card. A card is private data: a composition of shared primitives and control flow in `AbilityProgram`. Do not add a card-shaped fact field, a compound effect variant, or a card-name branch. Lift a legacy fact into the composable type and delete its old execution branch in the same change.
- Pick work from the private primitive backlog in order of complete cards unlocked. Measure progress in complete cards and complete decks, not commits, scenarios, catalog IDs or evidence files.
- Card data comes from two independent translations of the full printed text, rulings and Codex references (Astra and Claude). Agreement admits the data; disagreements go to a third reviewer. Review is stored against the normalised card text and survives engine changes.
- Prove each primitive once in Rust, including its negative cases and its checkpoint/replay behaviour, in a shared scenario harness. Existing rule tests are the regression net for a lift: they must pass unchanged, or the change must say which expectation was wrong and why.
- Status is computed, not stored. A card is supported when every primitive it uses is implemented and the suite passes at HEAD. No receipt is pinned to an engine hash, and nothing is revalidated by hand after a commit.
- A card that uses an unimplemented primitive or an unresolved clause is not playable; it fails closed at load. Nothing is silently dropped.
- One independent reviewer for a lift or a primitive that reuses existing timing. Two for a new timing boundary, a new representation or a kernel change.
- Keep one writer per conflicting area of the engine. `game.rs` holds the shared types; behaviour lives in `game/` by area. Put new behaviour in the file for its area, or a new one, not back in `game.rs`.
- TypeSafe Jev is available when useful for diagnosis, synthetic counterexamples, and play/probe proposals. Reuse the [existing adapters](docs/agent-evaluation.md) with configured private credentials. Send only approved synthetic redacted packets, never private authority or its derivatives. Jev does not define legality and is not required for rollouts.

## Working rules

- Direct repository work is the default. Use a GSD workflow only when the user requests it or the task benefits from phase planning, specialist review, or persistent debugging state.
- Inspect and reuse existing code before adding abstractions or dependencies.
- Prefer MCP servers for authoritative external data and connected services.
- Use Podman, not Docker, when containers are necessary.
- Run `pnpm verify` after changes. Run `pnpm authority:verify-private` only for authority-release work that has the required ignored local inputs.
- For Rust changes, use locked dependencies and run `cargo fmt --all -- --check`, `cargo check --workspace --all-targets --all-features --locked`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, and `cargo test --profile suite --workspace --all-features --locked`.
- While editing the engine, run `pnpm test:rust:affected` after each change. It runs every unit test plus the test files whose names or text match what changed. That is a guess by name, not a proof of coverage: it can miss tests that fail. Batch several primitives, then run `pnpm test:rust:full` once before a merge.
- Make one coherent verified commit per change and push each accepted batch to the authorized remote. A batch is complete only after its commit is confirmed on the remote; failed verification or push keeps it open. Keep private authority artifacts ignored. Delegate only independent work that benefits from parallel execution.

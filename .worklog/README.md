# Work log

Record the decisions that shaped your solution, and why you made them. Pick real choices you had to weigh, not every small step. Judges and reviewers read this alongside your code, demo and agent files.

Keep it short: a few lines per field is enough. Don't put your name or other personal details in this file.

## Linking decisions to your git history

Every decision must be traceable in your commits. Follow these three rules:

1. **Give each decision an ID**: `D1`, `D2`, `D3`, and so on, in the order you make them.
2. **Log it when you make it.** Add the entry to this file in the same commit as the first code that carries the decision out, or in an earlier commit. Don't write the log at the end.
3. **Tag every commit that carries the decision out** with a trailer on the last line of the commit message:

   ```
   Add retry wrapper for outbound HTTP calls

   Decision: D4
   ```

   A commit that carries out more than one decision gets one trailer line per decision.

Don't squash, rebase or force-push your history, because that removes the link between this log and your code.

Check your links before you submit:

```
git log --grep="Decision: D4" --oneline
git log --oneline -- .worklog/README.md
```

The first command should list the commits for that decision. The second should show this file growing over the five days, not appearing in one commit at the end.

## About your build

| | |
|---|---|
| Stack you built in | Rust (axum, tokio, sqlx + SQLite, reqwest) |
| Interface (API, CLI, UI, other) | JSON API + single-page web UI |
| Coding agent(s) and model(s) | Claude Code, Claude Opus 5.5 |
| LLM used in the agent feature | Google Gemini via the Gemini API (`gemini-flash-latest`, configurable); see D6 |
| Extensions built, if any | Transfer hints (what to skip because of a skill you know); replan diff; forced-failure demo mode |

## Decisions

### D1. Rust with axum, sqlx and SQLite

- **When:** day 5
- **Area:** architecture
- **Context:** the assigned distance allows Rust. We need an HTTP API, a small UI and persistence, all of it by the deadline.
- **Options considered:** axum or actix-web for HTTP; SQLite or PostgreSQL for storage; a separate frontend build or a page served by the binary.
- **Choice:** axum + tokio, sqlx on SQLite with embedded migrations, one binary that serves both the API and the page.
- **Why:** axum is the most common choice in the tokio ecosystem and is easy to test with `tower::ServiceExt::oneshot`. SQLite needs no setup for reviewers (`cargo run` and it works). Trade-off: no concurrent writers at scale, which doesn't matter here.
- **Agent's role:** I chose Rust and an API with a small UI. The agent proposed the crates and set up the project; I approved the plan before any code.
- **Commits:** see `git log --grep="Decision: D1"`
- **Looking back:** same choice.

### D2. Gap analysis that follows the skill graph

- **When:** day 5
- **Area:** data
- **Context:** `skills.json` is a tree (Next.js → Node.js → JavaScript). Taking the goal skills minus the known skills ignores that structure.
- **Options considered:** a flat set difference; walking the tree so prerequisites are added and children count as knowing their parents.
- **Choice:** walk the tree. Knowing a skill covers all its ancestors (TypeScript covers JavaScript). Each target brings its missing ancestors along as `prerequisite` items. Skills outside the graph (for example Rust) are kept by name. The path is ordered by depth, so parents always come first. Known skills that are siblings or ancestors of a gap skill produce a "skip this" hint and a lower estimate, except at beginner level.
- **Why:** the gap respects the graph's structure, and the order of the path comes out of it for free. The logic is pure functions, so it's unit-tested without I/O.
- **Agent's role:** the agent wrote the modules and tests. I kept the challenge rule that skills can be added and removed by hand.
- **Commits:** see `git log --grep="Decision: D2"`
- **Looking back:** a richer graph (edges beyond parent/child, such as "Docker before Kubernetes") would make ordering better.

### D3. The AI is never a single point of failure

- **When:** day 5
- **Area:** agent feature
- **Context:** judges check how the agent feature behaves when the LLM call fails.
- **Options considered:** AI only, showing an error on failure; AI with a deterministic fallback behind one interface.
- **Choice:** a `LearningAdvisor` trait (Claude client, test doubles) and a `Planner` that tries the AI, validates the answer and otherwise uses the offline planner (skill-name matching plus role templates for goals). Each result carries an `AiStatus` (`ai` / `fallback` / `off`) with a reason, which is stored per profile and shown as a banner. `LLM_MODE=fail` points the client at a dead address so the fallback can be shown on demand.
- **Why:** the user always gets a path, and the UI says honestly where it came from. Trade-off: the offline planner is plainer and can't map goals outside the graph.
- **Agent's role:** the agent proposed the trait and fallback design in the plan, which I approved.
- **Commits:** see `git log --grep="Decision: D3"`
- **Looking back:** same choice. With more time I'd cache AI answers per goal.

### D4. Raw HTTP to Claude with schema-constrained JSON, then validation

- **When:** day 5
- **Area:** agent feature
- **Context:** there's no official Anthropic SDK for Rust. Free-text answers would need fragile parsing.
- **Options considered:** a community crate; raw `reqwest` with structured outputs (`output_config.format` as a JSON schema).
- **Choice:** raw `reqwest` with a JSON schema for each call, parsed straight into serde structs. There's a timeout and one retry, only for 429, 5xx, 529 and network errors. `refusal` and `max_tokens` stop reasons count as failures. The planner then drops unknown skill ids, clamps estimates to 0.5–200 h, fills skipped steps offline, and keeps the AI's order only if prerequisites still come first.
- **Why:** few dependencies and full control over failure handling. The AI's output is treated as untrusted input. An integration test runs the real client against a fake Claude server (first call 529, then valid JSON).
- **Agent's role:** the agent wrote the client from the API docs and the tests with a fake server; there's no API key in this environment, so the wire format is tested only against the fake server.
- **Commits:** see `git log --grep="Decision: D4"`
- **Looking back:** I'd add the API's server-side refusal fallbacks once tested against the live API.

### D5. Static single page instead of server-rendered templates

- **When:** day 5
- **Area:** interface
- **Context:** the plan said askama templates with htmx. The API already returns everything the UI needs.
- **Options considered:** askama + htmx; one static HTML page with vanilla JS, compiled into the binary with `include_str!`.
- **Choice:** the static page. It covers the flow skills → goal → gap (add/remove) → path → checkboxes, re-planning with a diff, and the AI/fallback banners.
- **Why:** there's one source of truth (the JSON API), no template build step and no extra crates, and it's still one binary. All text is inserted with `textContent`/DOM nodes, so AI output can't inject HTML. Trade-off: less idiomatic Rust on the UI side.
- **Agent's role:** the agent suggested the switch to save time before the deadline.
- **Commits:** see `git log --grep="Decision: D5"`
- **Looking back:** fine for a demo; a larger UI would get a proper frontend.

### D6. Switch the LLM from Claude to Gemini

- **When:** day 5
- **Area:** agent feature
- **Context:** my Claude account has no API key access. The agent feature needs a real LLM in the demo, and the rules say a paid plan isn't required.
- **Options considered:** keep Claude (paid API account needed); Gemini through its OpenAI-compatible endpoint; Gemini through its own `generateContent` API.
- **Choice:** Gemini's own API with a free key, model `gemini-flash-latest` (configurable). The JSON schema goes in `responseJsonSchema`. If Gemini rejects the schema with a 400, the client switches once, and then for good, to plain JSON mode with the schema in the prompt. Thought parts are skipped, and safety blocks count as refusals.
- **Why:** free access. Forum reports said the OpenAI-compatible layer sometimes ignores schemas, so the native API is the safer route. The `LearningAdvisor` trait from D3 meant only the client and its tests changed; the planner, its validation and the fallback stayed the same.
- **Agent's role:** I asked for the switch. The agent first added Gemini next to Claude; I had that undone and asked for Gemini *instead of* Claude, which is what this commit does.
- **Commits:** see `git log --grep="Decision: D6"`
- **Looking back:** same choice given the constraint. Free-tier rate limits are the main risk, and the fallback planner covers them.

### D7. Give the coding agent a Rust rules skill

- **When:** day 5
- **Area:** agent setup
- **Context:** judges score how idiomatic the Rust is, and Rust is far from my home stack, so I can't always tell idiomatic code from merely working code.
- **Options considered:** rely on the model's defaults plus clippy; add a curated rules skill for Rust to the repo.
- **Choice:** vendor the MIT-licensed `rust-skills` skill (268 rules, each with an id) into `.claude/skills/rust-skills/`, and tell the agent in `CLAUDE.md` to use it when writing or reviewing Rust.
- **Why:** reviews can cite concrete rules (for example `async-fn-in-trait`, `err-no-unwrap-prod`), and the files live in the repo, so the setup is reproducible. Only `SKILL.md`, `rules/` and `references/` were copied, after reviewing them; the upstream scripts were left out.
- **Agent's role:** I picked the skill. The agent cloned the repo, reviewed the files for anything other than Rust guidance, and copied them in instead of running the `npx` installer.
- **Commits:** see `git log --grep="Decision: D7"`
- **Looking back:** next step is a review pass of the codebase against these rules.

### D8. Refactor against the rust-skills rules

- **When:** day 5
- **Area:** code quality
- **Context:** after adding the skill (D7), the agent reviewed the codebase against it.
- **Options considered:** fix only the high-impact findings; fix every finding, including low-priority style rules; leave the code as it was.
- **Choice:** fix everything that applied, with one documented exception:
  - `obs-no-sensitive-data`: the API key is an `ApiKey` newtype that prints `[redacted]`, and a test checks it.
  - `type-no-stringly`: step source, AI feature and AI mode are enums stored as SQL text. The `serde_json::to_value` workaround is gone.
  - `type-newtype-ids`: `ProfileId` and `StepId` newtypes. A step id can no longer be passed where a profile id is expected.
  - `api-parse-dont-validate`: `TryFrom<NewProfile> for ValidProfile`; the database only accepts a `ValidProfile`.
  - `own-borrow-over-clone`, `coll-set-membership`: no clone of the AI draft; deduplication uses a `HashSet` (and a `retain` closure with a side effect is gone).
  - `num-cast-try-from`: position counters instead of `usize as i64`; the percentage is clamped before casting.
  - `anti-empty-catch`, `err-expect-bugs-only`, `obs-structured-fields`: the Ctrl-C error is logged, one avoidable `expect` was removed, the listen address is a log field.
  - `proj-msrv-declare`, `lint-clippy-groups`: `rust-version = "1.85"`, clippy groups set in `[lints.clippy]`, `unsafe_code = "forbid"`.
  - **Not changed:** `async-fn-in-trait`. The advisor is used as `Arc<dyn LearningAdvisor>`, and native async trait methods are not dyn-compatible, which the rule itself names as its exception. The reason is written on the trait.
- **Why:** judges score idiomatic code. The database schema and the JSON API are unchanged, so existing data and the UI still work.
- **Agent's role:** the agent ran the review, wrote the refactor and checked it with tests, clippy and a smoke run of the server. I asked for the review.
- **Commits:** see `git log --grep="Decision: D8"`
- **Looking back:** more newtypes (skill names, hours) would go further, but they would touch the API shape.

## Anything else

- Built in a short window, so each decision lists day 5.
- The request format follows the Gemini API docs and is covered by fake-server tests.
- Next: cache AI answers, a "20 minutes before stand-up" mode that splits steps into short sessions, and edges between skills beyond parent/child.

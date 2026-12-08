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
| LLM used in the agent feature | Claude Opus 5.5 via the Messages API (`claude-opus-5-5`, configurable) |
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

## Anything else

Optional: known limitations, shortcuts you took because of the five-day window, or what you'd build next.

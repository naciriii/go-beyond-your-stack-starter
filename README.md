# Pathwise

**Stack: Rust** (axum, tokio, sqlx + SQLite, reqwest). **LLM: Google Gemini API.** The interface is a JSON API plus a single-page web UI.

Pathwise takes a developer's current skills and a goal in their own words, such as *"I want to build backend services in Go"*. It works out which skills are missing and builds an ordered learning path with time estimates. Where possible it also says what the developer can skip because of a skill they already have.

## Run it locally

Requirements: Rust 1.85+ (`rustup` from https://rustup.rs).

```bash
export GEMINI_API_KEY=...   # free key from https://aistudio.google.com/apikey; optional, without it the basic planner is used
cargo run
# open http://127.0.0.1:3000
```

| Env var | Default | Meaning |
|---|---|---|
| `GEMINI_API_KEY` | unset | Turns on the AI advisor |
| `GEMINI_MODEL` | `gemini-flash-latest` | Gemini model used by the advisor |
| `LLM_MODE` | unset | `off` disables AI; `fail` sends AI calls to an unreachable address to demo the fallback |
| `LLM_TIMEOUT_SECS` | `60` | Per-request timeout |
| `DATABASE_URL` | `sqlite://pathwise.db` | SQLite file, created and migrated on start |
| `BIND` | `127.0.0.1:3000` | Listen address |

Tests: `cargo test`. They need no API key, because the integration tests run against a fake Gemini server.

## The five core capabilities

| Capability | Where |
|---|---|
| **Skill profile**: skills with levels, years of experience, goal | `POST /api/profiles`, `GET /api/profiles/{id}` · `src/profile.rs` |
| **Gap analysis**: goal mapped onto `skills.json`, missing skills plus their prerequisites; skills can be added or removed | `POST /api/profiles/{id}/gap`, `DELETE /api/profiles/{id}/gap/{name}` · `src/gap.rs` |
| **Learning path**: parents before children, hours per step, "skip this, you know X" hints | `POST /api/profiles/{id}/path` · `src/path.rs` |
| **Progress check**: mark steps done, see what's next; changing the gap and re-planning keeps finished steps and reports what was added or removed | `POST /api/steps/{id}/done` (or `/undo`), `GET /api/profiles/{id}/next` · `src/progress.rs` |
| **Agent feature**: Gemini maps free-text goals to skills (including skills outside the graph, such as *Rust*) and writes tailored steps | `src/llm/`, `src/planner.rs` |

### When the LLM call fails

- Each call has a timeout and one retry with backoff, but only for errors worth retrying: 429, 5xx, 529 and network errors.
- Answers are constrained to a JSON schema and parsed into typed structs. If Gemini rejects the schema, the client switches to plain JSON mode with the schema in the prompt.
- After parsing, unknown skill ids are dropped, estimates are clamped, and missing steps are filled in by the basic planner. If the AI's order would put a skill before its prerequisite, the safe order is used instead.
- If anything still fails, the deterministic planner answers and the UI shows a **Fallback** banner with the reason. You always get a path.

To see the fallback, run `LLM_MODE=fail cargo run`.

## API sketch

```bash
curl -X POST localhost:3000/api/profiles -H 'content-type: application/json' -d '{
  "name": "Sam", "years_experience": 4, "goal": "Become a Go backend developer",
  "skills": [{"name": "TypeScript", "level": "expert"}, {"name": "Vue", "level": "expert"}]}'
curl -X POST localhost:3000/api/profiles/1/path
curl -X POST localhost:3000/api/steps/1/done
curl localhost:3000/api/profiles/1/next
```

## Repository

- `src/`: the service (see `CLAUDE.md` for the module map)
- `tests/api.rs`: end-to-end tests through the router
- `.worklog/README.md`: decision log
- `CLAUDE.md`, `.claude/skills/rust-skills/`: agent configuration (the Rust rules skill is vendored from [leonardomso/rust-skills](https://github.com/leonardomso/rust-skills), MIT)
- `agent-logs/`: sanitized Claude Code session logs (see `agent-logs/README.md`)
- `scripts/sanitize_session_logs.py`: the script that removes personal data from them
- `docs/`: the original challenge brief and stack tiers

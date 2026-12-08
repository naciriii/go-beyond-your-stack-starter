# Pathwise: agent instructions

Rust service (axum + sqlx/SQLite) that turns a developer's skills and goal into a learning path.
Challenge brief: `docs/CHALLENGE.md`. Decision log: `.worklog/README.md`.

## Commands
- `cargo test`: unit tests (in each module) plus `tests/api.rs` (full HTTP flow against a fake Gemini server)
- `cargo clippy --all-targets`: must stay warning-free
- `cargo fmt`
- `cargo run`: http://127.0.0.1:3000 (`LLM_MODE=fail` forces the AI fallback path)

## Layout
- `skills.rs`: skill graph from `skills.json` (bundled with `include_str!`)
- `gap.rs`, `path.rs`, `progress.rs`: pure domain logic. Keep them free of I/O.
- `llm/`: `LearningAdvisor` trait, Gemini client over raw HTTP, offline goal mapping
- `planner.rs`: AI first, validate the answer, fall back to offline. Always returns a result plus an `AiStatus`.
- `db.rs`: SQL only. `routes.rs`: HTTP only.

## Rules
- When writing or reviewing Rust, use the `rust-skills` skill (`.claude/skills/rust-skills/`) and cite rule ids in reviews.
- Never commit secrets. The API key comes only from `GEMINI_API_KEY`.
- Every AI answer is untrusted: drop unknown skill ids, clamp estimates, keep prerequisite order.
- Every decision gets an entry `Dn` in `.worklog/README.md` in the same commit as its code, and the commit ends with a `Decision: Dn` trailer.
- Never squash, rebase or force-push.

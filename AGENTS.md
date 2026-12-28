# Pank

- Follow the next approved phase in `PLAN.md`.
- Keep one feature per commit.
- Expect breaking changes.
- Do not maintain backward compatibility.
- Migrate existing data instead of keeping legacy code paths.
- Test terminal behavior through `tests/reload.exp`.
- Preserve the full transcript when changing working context.
- Use `/reload` for instructions and skills only.
- Restart Pank after changing Rust code.

## Architecture

**Rust provides capabilities. Scheme defines behavior.**

- Define application policy in `extensions/`.
- Keep Scheme behavior replaceable while Pank is running.
- Add a typed Rust capability only when existing capabilities are insufficient.
- Pass runtime events from Rust to Scheme.
- Let Scheme decide which actions to request.
- Execute those actions in Rust.
- Compose the UI in Scheme.
- Render it in Rust.
- Never duplicate Scheme policy in Rust.

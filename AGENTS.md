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

**Rust provides capabilities. Extensions define behavior.**

- Define application policy and UI composition in `extensions/`.
- Use Gleam for migrated features and Steel only for unported features.
- Remove the Steel implementation at cutover.
- Never run or fall back to a second implementation.
- Keep extensions replaceable while Pank is running.
- Give views only read-only facts.
- Render their output in Rust.
- Pass typed events to handlers.
- Authorize their requested effects in Rust with the caller's permissions and cancellation scope.
- Add a typed Rust capability only when existing capabilities are insufficient.
- Never duplicate extension policy in Rust.

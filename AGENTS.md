# Pank

- Expect breaking changes.
- Do not maintain backward compatibility.
- Migrate existing data instead of keeping legacy code paths.
- Test terminal behavior through `tests/reload.exp`.

## Before user review

- Verify Gleam extension changes through hot reload when the edited file is active.
- Install tested bundled extension changes for future sessions with `just install`.
- Use `just install --restart` only when review requires a new Rust host or an updated bundle without a live override.
- Verify the feature is available before asking the user to review it.

## Styleguide

- `just styleguide::run` starts the preview.
- Let the recipe register its random Tailnet port with apps-route.
- Verify and share `https://pank.jruz.mini/` instead of a localhost URL.

## Personal configuration

- Personal Pank config lives in `~/dev/projects/agent-config/pank/`.
- Preserve the user's custom `statusline.gleam` when changing statusline behavior.

## Architecture

**Rust provides capabilities. Extensions define behavior.**

- Define application policy and agent workflows in standard Gleam under `extensions/src/`.
- Give each decision one owner.
- Keep Rust independent of specific providers and integrations.
- Add a typed Rust capability only when existing capabilities cannot do the job.
- Give bundled and user extensions the same public API.
- Keep extensions independently replaceable while Pank is running.
- Remove the old implementation at cutover.

### Data flow

- Expose typed events and facts instead of another extension's internal state.
- Make invalid states unrepresentable at the boundary.
- Let handlers return new state and typed effect requests.
- Enforce the caller's permissions and cancellation scope in Rust.
- Report effect outcomes as events to the requesting extension.
- Compose the UI in pure Gleam views using read-only facts.
- Render the resulting UI descriptions in Rust.
- Report rejected edits while keeping the last working version active.

## References

- [Crush](https://github.com/charmbracelet/crush)
- [OpenCode](https://github.com/anomalyco/opencode)
- [Pi](https://github.com/earendil-works/pi)
- [Codex](https://github.com/openai/codex)
- [T3 Code](https://github.com/pingdotgg/t3code)

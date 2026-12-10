# Contributing to RustChat

Thank you for considering a contribution to RustChat. This guide describes the expected workflow and engineering standards. It may be refined as the project becomes active.

## Before contributing

- Read `README.md` and `CLAUDE.md`.
- Read the relevant architecture, database, API/realtime and security documentation.
- Check existing issues and pull requests before starting substantial work.
- For a significant architectural change, discuss the proposal and record the decision as an ADR in [docs/adr](adr/README.md) before or with the implementation.
- Report suspected security vulnerabilities privately, following [.github/SECURITY.md](../.github/SECURITY.md), not in public issues.

## Development principles

- Prefer small, focused changes.
- Preserve established architecture and naming conventions.
- Avoid unrelated refactoring in feature changes.
- Keep domain logic independent from frameworks and infrastructure.
- Validate and authorize operations on the backend.
- Handle errors explicitly; do not silently ignore failures.
- Consider accessibility, performance and resource limits.
- Do not add a dependency when a small, clear implementation using existing dependencies is sufficient.

## Code size and cleanliness

These limits apply to every change.

| What | Limit | Checked by |
|---|---|---|
| Source file, tests and stylesheets included | 600 lines; aim for under 400 | `sh scripts/check-file-length.sh` |
| Rust function | 300 lines (ceiling) | `cargo clippy` (`too_many_lines`, set in `backend/clippy.toml`) |
| TypeScript function, React components included | 300 lines (ceiling) | `pnpm lint` (`max-lines-per-function`) |

Frontend test files and end-to-end specs are exempt from the function limit, because `describe` blocks are functions. The file limit still applies to them.

The function ceiling is not the standard to write to:

| Function length | Meaning |
|---|---|
| Under 100 lines | What new code should normally be |
| 100 to 300 lines | Allowed with a clear reason, such as a flat list of cases that reads easily |
| Over 300 lines | CI fails |

Length is only a warning sign. Write code that follows these, which no tool can fully check, so reviewers do:

- Each function does one job that can be described without "and", and its name says which.
- A function keeps one level of detail: it either coordinates steps or performs one.
- Business decisions can be tested without a database or a browser.
- Return early instead of nesting deeply.
- Do not copy logic; share it.
- Comments explain why, not what the code already says.
- Split a growing file by area or responsibility, not at an arbitrary line.

### Existing exceptions

Functions that were already too long when the limits were added are marked where they are, with `#[expect(clippy::too_many_lines, reason = "predates the limit")]` or `// eslint-disable-next-line max-lines-per-function -- predates the limit`. Do not add new exceptions without a reason a reviewer accepts. When you shorten one of these functions, remove its marker (clippy fails if a Rust marker is no longer needed).

## Suggested workflow

1. Create a branch for the change.
2. Make the smallest coherent implementation.
3. Add or update tests.
4. Run formatting, linting, type checks and relevant tests.
5. Update documentation where behavior or contracts changed.
6. Review the diff for secrets, generated files, unrelated changes and licence concerns.
7. Open a pull request describing the motivation, implementation, tests and limitations.

## Branch and commit conventions

Suggested branch names:

```text
feature/message-reactions
fix/websocket-reconnect
docs/database-conventions
refactor/auth-session
```

Use clear commit messages. A conventional format is encouraged:

```text
feat(messaging): add message reactions
fix(realtime): handle reconnect cursor
docs(architecture): clarify module boundaries
test(auth): cover session revocation
```

## Testing expectations

### Backend
Run the relevant Rust tests and checks, for example:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

These are the backend quality checks used by CI. Run them from `backend/` (or with `--manifest-path backend/Cargo.toml` from the repository root). PostgreSQL integration tests require a reachable `DATABASE_URL`; see the local development instructions in [README.md](../README.md).

**Keep unit tests out of production source files.** Do not write an inline `mod tests { ... }` block. Declare the module in the source file and put its body in a child file:

```rust
// src/auth.rs
#[cfg(test)]
mod tests;
```

```rust
// src/auth/tests.rs  (use super::*; private items stay reachable)
```

For a crate root (`lib.rs`, `main.rs`) use a sibling file such as `src/tests.rs`. Cross-module integration tests continue to live in each crate's `tests/` directory.

### Frontend
Run the frontend checks from `frontend/`:

- TypeScript type checking
- Oxlint
- Vitest unit and component tests
- Playwright Chromium end-to-end keyboard and accessibility tests
- Production build

These correspond to `pnpm typecheck`, `pnpm lint`, `pnpm test`, `pnpm --filter @rustchat/web test:e2e` and `pnpm build` from `frontend/`. Install the browser once with `pnpm --filter @rustchat/web exec playwright install chromium`. axe-core scans cover the sign-in view, authenticated shell, new-conversation dialog, populated message history and channel workspace in light mode, plus the shell in dark mode. Browser keyboard coverage exercises workspace navigation, community join, settings, administration controls, modal focus restoration, and a conversation/message/community/channel workflow using stateful API mocks. Backend APIs are tested separately against PostgreSQL. Manual screen-reader review is still needed; axe and DOM accessibility checks cannot validate spoken output.

The opt-in `e2e/drafts-real.spec.ts` runs the actual web client and backend with two browser sessions. Start a local deployment with registration enabled, set `E2E_BASE_URL` to its web origin and `RUSTCHAT_REAL_E2E=1`, then run `pnpm --filter @rustchat/web exec playwright test e2e/drafts-real.spec.ts --workers=1`. The test only accepts a loopback origin and creates and deletes two generated accounts; account tombstones and sent messages are retained, so a disposable database is recommended. The regular Playwright run skips this test unless explicitly enabled.

Do not report a check as passing unless it was actually executed successfully.

## Security-sensitive changes

Authentication, authorization, cryptography, session handling, uploads and permission changes require particular care.

- Explain the threat or invariant the change addresses.
- Add tests for allowed and denied cases.
- Avoid exposing sensitive data in logs or error responses.
- Request review before introducing a new cryptographic dependency or changing an encryption protocol.

## Pull request description

Include:

- **Purpose:** What problem does this solve?
- **Changes:** What was changed?
- **Design:** Any important decisions or trade-offs.
- **Tests:** Exact checks run and their results.
- **Security:** Any security implications.
- **Documentation:** Which documents were updated?
- **Limitations:** Anything incomplete or requiring follow-up.

## Dependencies and licences

Prefer self-hostable, free and open-source tools. Review the licence and maintenance status of direct and transitive dependencies before adding them. Do not introduce a mandatory paid service without explicit approval.

## Code of conduct

Be respectful, constructive and considerate. Critique code and ideas, not people. A separate `CODE_OF_CONDUCT.md` can be added when the project adopts a specific community standard.

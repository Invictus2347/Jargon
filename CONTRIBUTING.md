# Contributing to Jargon

Bug reports, fixes and focused improvements are welcome. Before starting on a large change, open an
issue to discuss it, so the design can be agreed before the code is written.

## Build and test

Requirements and first-time setup are in the [README](README.md#build-from-source). The desktop app
lives in `apps/desktop`, the iPhone app in `apps/ios`.

Desktop, from `apps/desktop`:

```sh
bun install --frozen-lockfile
bun run check
```

`bun run check` is the gate. It runs formatting checks (Prettier, rustfmt, Ruff), ESLint and Ruff,
TypeScript, the JavaScript tests in `scripts/*.test.mjs`, the Python tests, `cargo test --locked
--workspace`, Clippy with warnings denied, the generated-contract checks and the frontend build. CI
runs the same steps on every pull request. While iterating you can run a part of it:

```sh
bun run test                          # JavaScript tests
cargo test --locked -p jargon-compose # one crate
bun run format                        # apply Prettier, rustfmt and Ruff formatting
```

iPhone, from `apps/ios`:

```sh
xcodegen generate
swift test --package-path Packages/JargonKit
xcodebuild -scheme Jargon -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build
```

## Generated contracts

Types that cross the boundary between Rust and the interface are defined in Rust and generated into
`apps/desktop/contracts/*.schema.json` and `apps/desktop/src/generated/contracts.ts`. Do not edit
those files by hand. After changing an exported Rust type:

```sh
bun run contracts:generate
```

and commit the regenerated files with the change. `bun run contracts:check` fails if they are out
of date. See [docs/architecture.md](docs/architecture.md#ipc-contracts).

## What a good pull request looks like

- **One concern.** A fix, a feature or a refactor, not all three. Refactors do not change
  behaviour; behaviour changes come with a test that fails before and passes after.
- **Rust keeps authority.** Sessions, permissions, consent, capture, provider requests and
  insertion are decided in Rust. The interface renders native state; it never simulates a
  successful recording, provider call or paste.
- **No silent fallbacks.** A failure is typed and shown to the user. A request never falls back to
  another provider or model, and nothing is retried against a paid provider automatically.
- **Consent stays explicit.** Nothing new leaves the Mac without the user's consent for that
  provider and that kind of data. Changes to what is sent, or when, also update
  [docs/privacy.md](docs/privacy.md).
- **Tests use synthetic data.** Tests must not call paid providers, capture real windows or
  publish anything.
- **New dependencies** are pinned to an exact version, and the pull request says why they are
  needed. The release workflow regenerates `apps/desktop/licenses/` with
  `node scripts/inventory-licenses.mjs` and fails if the committed notices differ, so run it and
  commit the result.
- **Docs follow the code.** If you change behaviour described in `docs/` or a README, update it in
  the same pull request.
- **`bun run check` passes**, and for iPhone changes, `swift test` and the simulator build.

Never commit model weights, credentials or API keys, recordings, personal transcripts, vault
databases or build output.

## Commit messages

Write the subject in the imperative and say what changes for the user or the code, for example
"Copy instead of pasting when the focused field is secure". Keep each commit to one concern. Use
the body for why, when it is not obvious.

## Licence of contributions

Jargon is licensed under the [MIT licence](LICENSE). By submitting a contribution you agree that it
is licensed under the same terms. Code adapted from another project must be under a compatible
licence and keep its notice; say where it came from in the pull request.

## Conduct

Everyone taking part is expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md). Report
security issues as described in [SECURITY.md](SECURITY.md), not in public issues.

## What changed

<!-- What this pull request changes and why. Link the issue it addresses, if any. -->

## How it was verified

<!-- Commands you ran and what you checked by hand, including macOS or iOS version for manual checks. -->

## Checklist

- [ ] `bun run check` passes in `apps/desktop` (for desktop changes)
- [ ] `swift test --package-path Packages/JargonKit` and the simulator build pass in `apps/ios` (for iPhone changes)
- [ ] Behaviour changes have a test that fails without the change
- [ ] Regenerated contracts are committed (`bun run contracts:generate`) if an exported Rust type changed
- [ ] Docs and READMEs that describe the changed behaviour are updated
- [ ] No credentials, model weights, recordings, transcripts or personal data are included

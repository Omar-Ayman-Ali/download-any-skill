# Contributing

Thanks for helping. The most useful things are clear bug reports and small fixes.

## Report a bug

Search the [open issues](https://github.com/Omar-Ayman-Ali/download-any-skill/issues) first, then use the bug form. Say what you did, what you expected and what happened. Found a security problem? Follow [SECURITY.md](./SECURITY.md) instead.

## Suggest something

Ideas go in [Discussions](https://github.com/Omar-Ayman-Ali/download-any-skill/discussions/categories/ideas). Ask there before you build a feature, so your work is not wasted.

A category or topic is missing or gives poor results? They are all in [`src/discover/categories.ts`](./src/discover/categories.ts), and a pull request that changes only that file is easy to accept. Try the search words in the app first.

## Set up

You need Node with pnpm, Rust and the [Tauri system packages](https://v2.tauri.app/start/prerequisites/).

```bash
pnpm install
pnpm app    # the whole app
pnpm dev    # only the interface, in a browser, with made-up data
```

[How it works](./docs/how-it-works.md) explains how the parts fit together.

## Open a pull request

- Fix one thing.
- Run the checks:

  ```bash
  pnpm typecheck && pnpm test
  cargo fmt --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  ```

- Tests must not touch your real home folder or need the network. Put a live network test behind `#[ignore]`.
- For a change you can see, add a picture before and after, in light and dark.
- Say how you checked that it works.

Used a coding agent? Fine. [AGENTS.md](./AGENTS.md) has the rules it needs, and you should understand the change yourself.

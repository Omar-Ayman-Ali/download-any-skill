# Working in this repo

Read `docs/how-it-works.md` first. It says what the app does, how the parts fit, and the safety rules.

- `crates/skill-types/src/lib.rs` and `src/lib/types.ts` describe the same shapes. Change both together.
- `skill-registry` is network only. `skill-library` is disk only. Neither may depend on the other.
- `src-tauri/src/main.rs` stays thin: no logic beyond joining the crates.
- `skill-mcp` is what agents get. Nothing but the protocol may be written to stdout there.
- Style with the tokens in `src/styles/tokens.css`. No hard-coded colors. Check light and dark.
- Animate with the motion tokens there, or `src/lib/motion.ts`. Never set `transform` next to `scale`,
  `rotate` or `translate`: the CSS minifier merges them and the element gets stuck.
- Reuse `src/ui` before adding a component.
- Tests never touch the real home folder and never need the network. Live network tests are `#[ignore]`.

## Commands

| | |
| --- | --- |
| Run the app | `pnpm app` |
| UI alone in a browser, with mock data | `pnpm dev` |
| The MCP server | `cargo run -- mcp` |
| UI checks | `pnpm typecheck && pnpm test` |
| Rust checks | `cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` |
| Live network tests | `cargo test -p skill-registry -- --ignored` |

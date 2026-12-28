# WPKeep

A desktop application for managing many WordPress installations across different hosting environments.

WPKeep is in early development and cannot manage a site yet.

## Run it

You need Node.js 22, Rust 1.89 or later, and the [system libraries Tauri needs](https://v2.tauri.app/start/prerequisites/).

```sh
npm install
npm run tauri dev
```

## Check a change

```sh
npm test
npm run build
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Run `npm run build` before the Rust commands, because the app embeds the built interface.

After changing a Rust type that the interface uses, update its TypeScript version:

```sh
WPKEEP_UPDATE_TYPES=1 cargo test -p wpkeep
```

## Layout

| Folder | Holds |
|---|---|
| `crates/wpkeep-core` | Contracts and rules. Knows no protocol, storage or interface |
| `crates/wpkeep-infra` | Storage, the operating system vault and logging |
| `crates/wpkeep-testkit` | Fakes and shared test suites |
| `src-tauri` | App startup and the commands the interface may call |
| `ui` | The interface |
| `docs/adr` | Architecture decisions and the reasons for them |

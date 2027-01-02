# WPKeep

A desktop application for managing many WordPress installations across different hosting environments.

WPKeep is in early development. It connects to WordPress sites over SSH and shows their versions, plugins and themes, and which of them have updates. It can update WordPress, plugins and themes, switch plugins on and off, and change the theme, on several sites at once. It can also install all updates of a site in one go, with one backup before and a check after each, and do that by itself on a daily or weekly schedule for the sites that you choose. It shows which of WordPress's scheduled tasks are overdue, and can have the site run them, also by itself while it is open. Nothing else on a site can be changed yet.

For that, a server needs WP-CLI 2.10 or newer and an account that can run commands. WPKeep looks for the site's folder and for WP-CLI by itself. Where that isn't possible, the WPKeep Agent can read a site over HTTPS. WPKeep can put it there over SSH or SFTP. Over SFTP, WPKeep also shows a site's files, and can upload, download, edit, rename and delete them. It keeps what it replaces or deletes for 30 days, so you can put it back.

## Run it

You need Node.js 22, Rust 1.89 or later, and the [system libraries Tauri needs](https://v2.tauri.app/start/prerequisites/).

```sh
npm install
npm run tauri dev
```

To try it with a pretend connection, whose password is `demo`:

```sh
npm run tauri dev -- --features fake-adapters
```

## Check a change

```sh
npm test
npm run build
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

With Docker, this checks SSH and WP-CLI against real servers in containers:

```sh
crates/wpkeep-ssh/tests/server/run.sh
```

This checks SFTP against OpenSSH and ProFTPD:

```sh
crates/wpkeep-sftp/tests/server/run.sh
```

And this checks the WPKeep Agent on Apache and Nginx, with PHP 7.4 to 8.5:

```sh
crates/wpkeep-agent/tests/server/run.sh
```

Run `npm run build` before the Rust commands, because the app embeds the built interface.

After changing a Rust type that the interface uses, or a tool that Claude can use, update its copy for TypeScript:

```sh
WPKEEP_UPDATE_TYPES=1 cargo test -p wpkeep
```

## Layout

| Folder | Holds |
|---|---|
| `agent` | The WPKeep Agent, the PHP program for sites without SSH |
| `crates/wpkeep-core` | Contracts and rules. Knows no protocol, storage or interface |
| `crates/wpkeep-infra` | Storage, the operating system vault and logging |
| `crates/wpkeep-sftp` | Works with a site's files over SFTP. The only crate that knows the SFTP library |
| `crates/wpkeep-ssh` | Connections over SSH. The only crate that knows the SSH library |
| `crates/wpkeep-agent` | Reads sites through the agent, with signed requests over HTTPS |
| `crates/wpkeep-testkit` | Fakes and shared test suites |
| `src-tauri` | App startup and the commands the interface may call |
| `claude` | The extension that connects the Claude app to WPKeep |
| `ui` | The interface. Colours and sizes are in `ui/src/tokens.css` |
| `docs/adr` | Architecture decisions and the reasons for them |

[Releasing WPKeep](docs/releasing.md) explains how a new version reaches installed copies.

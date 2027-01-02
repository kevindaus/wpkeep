# WPKeep

A desktop application for managing many WordPress installations across different hosting environments.

WPKeep is in early development. [What it can do today](#what-it-can-do-today) lists what works.

## Install

**[Download WPKeep from the releases page](https://github.com/kevindaus/wpkeep/releases)**

The first version isn't published yet, so that page is still empty. Until then, [run WPKeep from its source](#run-it).

Each release will have one file for each system:

| System | File to download | The first time |
|---|---|---|
| macOS, Apple or Intel | the one ending in `_macos.dmg` | macOS blocks the first start. Allow WPKeep under **System Settings**, **Privacy & Security** |
| Windows, 64-bit | the one ending in `_windows-x64-setup.exe` | Windows warns about an unknown publisher |
| Linux, 64-bit | the one ending in `_linux-x64.AppImage` | Make the file executable, and keep it in a folder where you may change files |

The warnings appear because WPKeep has no paid Apple or Windows certificate yet.

## Philosophy

Hosts differ. One gives you a whole server, another only a file manager. WPKeep should feel the same on all of them, and be honest about what each one allows.

- **No single way in.** SSH, SFTP and the WPKeep Agent are independent of each other. A site needs only one of them, and features don't care which one it is.
- **Security comes first.** We don't weaken it to support one more host. Logins are encrypted on your computer, with the key in the operating system's password store. The agent only runs actions from a fixed list, never code that someone sends it.
- **Ask for as little as possible.** WPKeep doesn't expect root access, and each action gets only the permissions it needs.
- **Say what isn't possible.** WPKeep finds out what a site supports. If something doesn't work there, it says so and doesn't pretend.
- **Being able to isn't being allowed to.** WPKeep shows what will change, and on which sites, before you agree to it.
- **Expect things to break.** Connections drop and updates fail. WPKeep checks the result on the site, reports what it finds, and never repeats an uncertain change by itself.
- **Build the foundation first.** A new way to connect shouldn't mean rewriting the features. We keep the parts separate, and add nothing before it is needed.

These are the goals that we build towards, and not all of them are finished. The [architecture decisions](docs/adr) explain how each one turns into code, and what it costs.

## What it can do today

| | SSH | SFTP | WPKeep Agent |
|---|---|---|---|
| Show versions, plugins, themes and known updates | Yes | No | Yes |
| Update WordPress, plugins and themes, on several sites at once | Yes | No | Not yet |
| Install updates by itself, daily or weekly, on the sites you choose | Yes | No | Not yet |
| Switch plugins on and off, and change the theme | Yes | No | Not yet |
| Back up and restore a site | Yes | Not yet | Not yet |
| Show WordPress's overdue scheduled tasks | Yes | No | Not yet |
| Browse, upload, download, edit, rename and delete files | No | Yes | No |

A site can use several of these together. Without logging in, WPKeep also checks whether each website is up, and can ask WordPress to run its overdue tasks.

Whatever WPKeep does by itself happens only while it is open. Automatic updates, scheduled backups and running tasks automatically are off until you switch them on.

You can also connect the Claude app on macOS or Windows. Claude then sees versions, plugins, themes, backups and whether the website is up, only for the sites you share. It can ask for updates, backups, or switching plugins and themes, and nothing happens until you click **Allow** in WPKeep. Claude never gets logins or files. What it reads goes to Anthropic.

Database tools aren't available yet.

- **SSH** needs WP-CLI 2.10 or newer on the server, and an account that can run commands. WPKeep looks for WP-CLI and the site's folder by itself.
- **SFTP** needs no commands on the server. WPKeep keeps what it replaces or deletes for 30 days, so you can put it back. It asks first if a change is too large for that. With a `root` login, it only shows and downloads files.
- **The WPKeep Agent** is a small PHP program for sites without SSH. WPKeep can put it on a site over SSH or SFTP, or you upload it yourself. It needs HTTPS, PHP 7.4 and WordPress 6.0 or newer.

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

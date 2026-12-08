# Plugins

Ferrocord plugins add features without putting them in the base app. A
plugin is a small **WebAssembly module** plus a **manifest**. There is no web
stack: no CSS, no JavaScript, no webview. Plugins never draw: they declare
commands, menu items, settings and message decorations, and the host renders
all of it with the app's own theme.

> **Plugins are third-party code.** Ferrocord sandboxes them and limits each
> one to the permissions you grant, but only install plugins you trust.
> A plugin that automates your account (a "selfbot": automatic replies,
> spam, scheduled messages, scraping) breaks Discord's Terms of Service and
> can get the account banned. The host refuses that kind of use (see
> [Permission model](#3-permission-model)); do not write, share or install
> such plugins.

Plugins are installed from the **community catalog** (User Settings →
Plugins → Browse), from a **`.ferroplug` file** (Install from file…, or drop
it on the Plugins page), or by copying them into the plugins folder.

Contents: [1. Install](#1-install-and-manage) ·
[1.1 Packages](#11-plugin-packages-ferroplug) · [1.2 Catalog](#12-the-community-catalog) ·
[2. Manifest](#2-the-manifest-plugintoml) · [3. Permissions](#3-permission-model) ·
[4. Limits](#4-limits) · [5. Extension points](#5-extension-points) ·
[6. ABI](#6-the-abi-version-1) · [7. SDK guide](#7-rust-sdk-guide) ·
[8. Other languages](#8-other-languages) · [9. Cost](#9-cost-and-runtime-choice) ·
[10. Host internals](#10-host-internals)

## 1. Install and manage

A plugin is either a **folder** or a **`.ferroplug` file** (a zip) holding
`plugin.toml` and `plugin.wasm`, placed in the plugins folder (the
installer below always writes a folder, `plugins/<id>/`):

| OS | Plugins folder |
|---|---|
| Linux | `~/.config/ferrocord/plugins/` (`$XDG_CONFIG_HOME`) |
| Windows | `%APPDATA%\ferro\ferrocord\config\plugins\` |
| macOS | `~/Library/Application Support/dev.ferro.ferrocord/plugins/` |

`FERROCORD_PLUGINS_DIR` overrides it (also in `--mock` mode, which otherwise
has no plugins folder).

User Settings → **Plugins** (last sidebar category) lists what is installed. Every plugin is
**off by default**. Turning one on shows everything it may do (its
permissions and, for network access, every host it can reach) and needs a
click on **Enable**. The choice, the granted permissions and the plugin's
settings are saved in `plugins/state.json`. If a new version of a plugin asks
for more permissions or hosts, it is turned off until you enable it again.

**Open plugins folder** opens the folder in the file manager. **Reload
plugins** rescans the folder and restarts every enabled plugin from disk
(hot reload while developing one). **Uninstall** (on each plugin) deletes
its files, its record in `state.json` (grants, settings) and its private
store, after a confirmation.

### 1.1 Plugin packages (`.ferroplug`)

A package is a zip file named `<id>-<version>.ferroplug` (a `.zip` with the
same content is accepted too):

```
word-highlighter-1.0.0.ferroplug
├── plugin.toml     required: the manifest (§2)
├── plugin.wasm     required: the module (§6)
├── icon.png        optional: PNG, at most 256 KiB
├── README.md       optional, at most 256 KiB
└── LICENSE         optional (or LICENSE.md / LICENSE.txt), at most 256 KiB
```

The files may also sit inside one top-level folder (what zipping a folder
produces). Anything else in the archive is ignored: only these files are
copied. Build one with `cd dist/word-highlighter && zip ../word-highlighter-1.0.0.ferroplug plugin.toml plugin.wasm`.

**Install from file…** (Installed tab) picks a package with the file dialog;
dropping a package on the Plugins page does the same. The app reads the
manifest first and shows the plugin's permissions and hosts; nothing is
written until you click **Install**. The installer then:

1. refuses packages over 16 MiB, archives with more than 64 entries or
   unpacking to more than 24 MiB (counted as bytes are written, not as the
   zip claims), entries with absolute paths, `..`, drive letters, symlinks
   or other special files (the updater's extractor, `update::extract`);
2. unpacks into a hidden staging folder inside the plugins folder
   (`.install-<random>`; dot entries are never scanned as plugins, and
   leftovers of an install cut short are removed on the next scan);
3. validates `plugin.toml` (§2) and `plugin.wasm` (magic, 8 MiB cap) and
   **instantiates the module** under the normal limits (16 MiB memory, load
   fuel, no storage) to check its exports and `fc_abi_version`. No hook is
   called;
4. renames the staged folder to `plugins/<id>/`. An installed copy of the
   same id is swapped out (and put back if the rename fails); a copy under
   another name (`<id>.ferroplug`, a differently named folder) is removed
   afterwards. A folder `plugins/<id>/` holding something else is never
   overwritten.

On any failure nothing is installed and the previous version stays.

**A new plugin is installed turned off.** Installing never grants anything:
you still turn it on and accept its permissions (§3). **An update keeps its
state**: grants and settings live in `state.json` under the plugin id, so a
new version with the same (or fewer) permissions keeps running with its
settings; one that asks for more permissions or hosts is turned off until
you enable it again and review them.

### 1.2 The community catalog

The **Browse** tab lists community plugins from the public repository
[FerroApps/Ferrocord-plugins](https://github.com/FerroApps/Ferrocord-plugins),
which holds one `index.json` (fetched from
`https://raw.githubusercontent.com/FerroApps/Ferrocord-plugins/main/index.json`;
`FERROCORD_PLUGIN_INDEX_URL` overrides it with an `https://` URL, or
`http://` to loopback for tests). Plugin authors publish their `.ferroplug`
on their own repository's GitHub Releases and open a pull request adding an
entry; see that repository's README and CONTRIBUTING.

The index is fetched **only when you open the Browse tab** (or press
Refresh): never at startup and never in `--mock` / `--screenshot` mode,
which use a built-in sample index. It is cached in the cache folder
(`plugin-index.json`) and revalidated with its `ETag` (`If-None-Match`), so
an unchanged index costs one `304`. If the network fails, the cached copy is
shown.

```json
{
  "schema": 1,
  "plugins": [
    {
      "id": "fixembeds",
      "name": "FixEmbeds",
      "version": "1.0.0",
      "author": "Dasemu",
      "description": "Rewrites X/Twitter, Instagram, TikTok, Reddit, Bluesky and Pixiv links to embed-fixing mirrors before you send them.",
      "api_version": 1,
      "permissions": ["clipboard", "transform_outgoing"],
      "network_hosts": [],
      "homepage": "https://github.com/Dasemu/ferrocord-plugin-fixembeds",
      "license": "MIT",
      "icon_url": "",
      "download_url": "https://github.com/Dasemu/ferrocord-plugin-fixembeds/releases/download/v1.0.0/fixembeds-1.0.0.ferroplug",
      "sha256": "b73e5c17f822d7a5b3f4b97acd30fbaa594e78c58274a22b01657823ff3ca046",
      "size": 77447
    }
  ]
}
```

`id`, `name`, `version`, `author`, `description`, `api_version`,
`permissions` and `network_hosts` mirror `plugin.toml` (the catalog's CI
checks that they match the package). The rest is **catalog-only metadata**:
`min_app_version` (optional), `homepage` (source link), `license`,
`icon_url`, `download_url`, `sha256` and `size` (bytes; a download of
another size is refused, like a checksum mismatch). The catalog repository
publishes a JSON schema and validates every pull request. Unknown fields are ignored (anywhere), so the format can grow;
a breaking change raises `schema`, and an app that does not know the new
schema says so instead of guessing.

Additions, updates and removals reach the catalog only as reviewed pull
requests to that repository, and the app reads `main`, so it lists only
merged entries.

Index entries are **untrusted data**. Each entry is parsed on its own (an
invalid one is skipped, not fatal); text is stripped of control and bidi
characters and capped (name 64, author 64, description 300 characters);
links must be `https://`; `download_url` must be on `github.com`,
`objects.githubusercontent.com`, `release-assets.githubusercontent.com` or
`raw.githubusercontent.com` (redirects only to those); an entry for another
plugin ABI, a newer app or an unknown permission is listed but cannot be
installed. Nothing from the index is ever executed.

Each card shows the name, author, description, permissions and hosts, an
**Installed** / **Update available** badge and a **Source** link (opened in
the browser). **Install** / **Update** shows the permissions first; on
confirm the package is downloaded (16 MiB cap, 2 min timeout, async on the
app's runtime), its **SHA-256 must match the index**, and it goes through
exactly the install path of §1.1, which also checks that the package's id
is the entry's id. Network and file work never runs on tokio's blocking
pool (quit waits for that pool): downloads are async tasks dropped at exit,
file work runs on detached threads.

The plugin's private store (`storage` permission) lives in
`<data dir>/plugins.sqlite3`.

## 2. The manifest (`plugin.toml`)

```toml
id = "word-highlighter"          # a-z 0-9 . _ -, at most 64; unique
name = "Word Highlighter"
version = "1.0.0"
author = "Ferrocord contributors"
description = "Highlights messages that contain any of your words."
api_version = 1                  # the ABI this plugin was built for
permissions = ["read_messages", "decorations"]
network_hosts = []               # with the "network" permission only
# user_network_hosts = true      # the user may add hosts (needs "network")
events = ["message_create", "message_update", "history"]

[[settings]]                     # rendered by the host on the Plugins page
key = "words"                    # a-z 0-9 _
type = "string"                  # bool | int | string | choice | secret
label = "Words"
description = "Comma-separated, case-insensitive."
default = "ferrocord, rust"
max_len = 300                    # string / secret (default 200, max 4000)
# min = 1, max = 10              # int only
# choices = ["a", "b"]           # choice only (1-16)

[[commands]]                     # local /commands (at most 16)
name = "lenny"
description = "Sends ( ͡° ͜ʖ ͡°)"

[[actions]]                      # message context-menu items (at most 4)
id = "copy-quote"
label = "Copy as Quote"
# when = ["others", "has_links"] # optional: shown only where all hold
```

**Secret settings** (`type = "secret"`, for API keys) have no `default`
(or `default = ""`). The Plugins page shows a masked box that is never
filled back with the stored value, with **Save** and **Clear**; the value
goes to the system keyring (Secret Service / Keychain / Credential
Manager; an in-memory store in `--mock`) under
`plugin:<id>:<key>`, never into `state.json` (which only records *that*
the key is set) and never into logs. The plugin reads it like any other
setting (`LoadInfo.settings`, `get_setting`, `setting_changed`); the
plugin thread reads the keyring when the plugin starts, never the UI
thread. A plugin may also `set_setting` a secret (a token it obtained):
it is routed to the keyring too. Uninstalling deletes the plugin's
secrets.

**User-added hosts** (`user_network_hosts = true`, needs `network`;
`network_hosts` may then be empty): the plugin's card gets an **Extra
hosts** list where the user adds hosts (at most 8), e.g. their own
translation server. What they type is normalised (`https://Api.Example.com/x`
→ `api.example.com`) and must pass the manifest host rules (bare
lowercase domain, no IP, port or wildcard) plus: no single-label or
private / special-use names (`localhost`, `.local`, `.lan`, `.home`,
`.internal`, `.intranet`, `.corp`, `.arpa`, `.onion`) and no Discord
hosts. They are stored in `state.json`, kept while the plugin is off,
re-validated when read, listed in the enable prompt ("and the hosts you
add on its card"), and checked twice like manifest hosts (plugin thread
and app). Adding one is the user's own consent, so it does not turn the
plugin off.

**Action conditions** (`when`): `mine`, `others`, `has_links`
(`http(s)://` in the text), `has_attachments`, `has_embeds`,
`has_content`, `in_guild`, `in_dm`. All listed conditions must hold for
the item to appear in a message's menu; an unknown condition is a
manifest error.

**Compatibility rule.** Unknown *top-level* keys are ignored with a logged
warning (and shown on the plugin's card), so a manifest written for a newer
Ferrocord still loads in an older one. Unknown keys *inside*
`[[settings]]`, `[[commands]]` and `[[actions]]` are errors, as are unknown
permissions and events: those would change what a plugin can do, so they
are never silently dropped. New manifest fields must be optional; store
metadata (homepage, icon, minimum app version) belongs in the catalog's
`index.json` (§1.2), not in `plugin.toml`. (Ferrocord 0.22.3 and older
refuse every unknown key, so do not add top-level keys while those versions
are in use. `user_network_hosts`, `type = "secret"` and `when` need a
Ferrocord with this host revision: older ones refuse or ignore them.)
Events must be backed by their permission (`message_*` and `history` need
`read_messages`, `presence` needs `read_presence`). `network` needs
`network_hosts` or `user_network_hosts`; hosts are bare lowercase domain names (no
scheme, port, IP address or wildcard).

## 3. Permission model

The sandbox is the WebAssembly module itself: a plugin can only call the
two functions the host imports into it (`host_call`, `host_take`). It has no
file system, no clock, no sockets, no threads and no access to the app's
memory, so it can never read the Discord token, the keyring, the cache or
arbitrary files. Each host operation then checks a permission:

| Permission | Allows | Restriction |
|---|---|---|
| — | `log`, `toast`, `get_setting` / `set_setting` (schema-checked), `now_ms` | one toast per hook call |
| `read_messages` | `message_create` / `message_update` / `message_delete` / `history` events, `self_user`, `lookup_users`, `LoadInfo.self_user_id` | read-only, asynchronous; lookups use only what the app already holds |
| `read_presence` | `presence` events | read-only |
| `transform_outgoing` | the outgoing transform hook | pure: only settings, log, clock |
| `send_messages` | `send_message(text)` | **only during a user action** (see below), one message per action, to the action's channel, ≤ 2000 chars |
| `reactions` | `add_reaction(emoji)` | user action only, Unicode emoji, on the action's message |
| `clipboard` | `clipboard_write(text)` | user action only; copied as is, ≤ 8000 chars |
| `composer` | `composer_insert(text)` | user action only; inserted as is (spaces kept), ≤ 4000 chars |
| `storage` | `kv_get` / `kv_set` / `kv_delete` | own namespace, quotas (§4) |
| `network` | `http_fetch` | HTTPS `GET`/`POST` to `network_hosts` (and user-added hosts) only, default port, no redirects, no cookies |
| `decorations` | `decorate(message, [...])`, `clear_decorations` | ≤ 4 per message, ≤ 100 chars each |

**User actions.** A *grant* is created only when the user explicitly runs a
plugin's `/command` (typing it and pressing Enter) or picks its menu item.
It is scoped to that channel (and message), lasts 30 s (so an action can
make one HTTP round trip and send its result, e.g. a translation) and allows
one `send_message`. Events, the transform, settings changes, timers and
answers to requests not started by a user action carry no grant:
`send_message` there returns `NOT_USER_ACTION`. Plugins have no timers at
all. This is what makes automatic replies or scheduled messages impossible.

**No raw traffic.** Plugins cannot open connections to Discord, send gateway
payloads or call arbitrary REST routes. `send_message` and `add_reaction`
are typed requests that the app performs with its own code paths: the same
endpoints, headers, nonce handling and rate limiter as when you type the
message yourself. `http_fetch` uses a separate client (no Discord headers,
no cookies, no token) and the allowlist is checked twice: in the plugin
thread and again in the app before the request leaves.

**Faults.** Every call runs under `catch_unwind` with a fuel budget and a
memory cap. A trap (a Rust panic is an `unreachable` trap), running out of
fuel or broken ABI use is a *fault*: the call's requests are dropped, the
instance is restarted from scratch (its settings are kept), and after three
faults the plugin is turned off with a toast and the reason is shown on the
Plugins page. Nothing a plugin does can crash or freeze the app.

## 4. Limits

| What | Limit |
|---|---|
| `plugin.wasm` | 8 MiB; `.ferroplug` 16 MiB; `plugin.toml` 64 KiB |
| Linear memory | 16 MiB (one memory, `memory.grow` beyond fails) |
| Fuel (≈ wasm instructions) | load 50 M · event / setting 50 M · transform 20 M · command / action / HTTP answer 100 M |
| Transform chain | 150 ms wall clock in the plugin thread; the app sends the original text after 300 ms |
| Host calls per hook | 256; input ≤ 256 KiB, result ≤ 256 KiB |
| Event queue | 256 events; channel switches and history coalesce; the oldest is dropped when full |
| Key-value store | key ≤ 128 B, value ≤ 64 KiB, 1 MiB and 1024 keys per plugin |
| HTTP | 4 in flight per plugin; request body 64 KiB, 16 headers; response 1 MiB; 10 s timeout |
| Decorations | 4 per plugin and message, text 100 chars, tooltip 200; 4096 decorated messages kept in memory; 4096 persisted messages per plugin (oldest dropped) |
| Toast | 200 chars, one per hook call |
| Transform notice | 100 chars, one line; one toast per plugin every 5 s |
| `lookup_users` | 100 ids per call |
| User-added hosts | 8 per plugin |
| Faults | 3, then the plugin is turned off |

## 5. Extension points

All of them are declarative: the plugin returns data, the host draws.

1. **Lifecycle** — `load` (with the current settings) and `unload`
   (disable, reload, quit). Settings declared in the manifest are rendered
   on the Plugins page; changes reach the plugin through `setting_changed`.
2. **Observers** — `message_create`, `message_update`, `message_delete`,
   `history` (the newest ≤ 50 loaded messages of a channel when it opens or
   a page of history arrives, so decorations cover what is on screen),
   `channel_switch`, `presence`. Delivered read-only and asynchronously on
   the plugin thread; the UI never waits for them.
3. **Outgoing transform** — rewrites the composer text before it is sent
   (text replacements, `/shrug`-style shortcuts). Plugins run in load order,
   each one sees the previous one's output. Not applied to edits or file
   captions. The output may carry a `notice` (≤ 100 characters, one line,
   e.g. "2 links cleaned"), shown as a toast after the send, at most once
   every 5 s per plugin.
4. **Local commands** — `/name args` typed in the composer runs the plugin
   that registered `name` instead of sending; unknown `/words` are sent as
   normal text.
5. **Message context-menu actions** — extra items at the end of a message's
   right-click menu, optionally only on some messages (`when`, §2).
6. **Message decorations** — `badge` (a pill under the message), `line`
   (a muted line, e.g. a translation) and `highlight` (tints the row; its
   text is shown as a badge). Each may have a `tooltip`, shown on hover
   over the badge or the line (a `highlight` without text has nothing to
   hover). With `persist = true` the host keeps the decorations of that
   message across restarts in the plugin store file (`plugins.sqlite3`,
   at most 4096 messages per plugin, least recently used dropped) and
   shows them again when the message loads (channel open, history pages),
   without calling the plugin; any later `decorate` of the message
   replaces or removes the stored copy. Persisted decorations are deleted
   when the plugin is turned off (by the user or after faults), uninstalled,
   or calls `clear_decorations`.
7. **Host calls** — see §3 and §6.

## 6. The ABI (version 1)

Core WebAssembly (`wasm32`), no WASI, no component model. All payloads are
**MessagePack**, structs encoded as **maps keyed by field name**, so fields
can be added later without breaking older plugins (unknown keys are ignored,
missing ones default). Enums with data carry a `"type"` key. Setting values
are an untagged bool / integer / string. Byte fields are `bin`. The Rust
definitions in `crates/ferrocord-plugin-sdk/src/abi.rs` are the reference.

### Guest exports

| Export | Signature | Meaning |
|---|---|---|
| `memory` | memory | the only linear memory |
| `fc_abi_version` | `() -> i32` | must return `1` |
| `fc_alloc` | `(len: i32) -> i32` | returns a buffer of `len` bytes; the host writes a hook input into it and passes it to `fc_call`, which owns it from then on |
| `fc_call` | `(hook: i32, ptr: i32, len: i32) -> i64` | runs a hook. Returns `0` (no output), `-1` (input not understood; not a fault) or `(out_ptr << 32) \| out_len` pointing at the MessagePack output, which must stay valid until the next call |

A start function, if any, runs during instantiation under the load fuel.

### Hooks (`fc_call` first argument)

| Id | Hook | Input | Output |
|---|---|---|---|
| 1 | load | `LoadInfo {api_version, plugin_id, settings, locale, self_user_id}` (`locale`: the UI language, `"en"` / `"es"`; empty from older hosts. `self_user_id`: the logged-in user, only with `read_messages`, nil before the account is ready / in mock mode: call `self_user` later) | — |
| 2 | unload | empty | — |
| 3 | event | `Event` (`{"type": "message_create", "message": {...}}`, ...) | — |
| 4 | transform | `TransformInput {channel_id, text}` | `TransformOutput {text: nil \| str, notice: nil \| str}` |
| 5 | command | `CommandInput {name, args, channel_id, guild_id}` | — |
| 6 | action | `ActionInput {action, message: MessageInfo}` | — |
| 7 | setting_changed | `SettingChanged {key, value}` | — |
| 8 | http_response | `HttpResponse {request_id, status, body, error}` | — |
| 9 | users | `UsersResult {request_id, guild_id, users: [UserInfo]}` | — |

`message_update` events are `{id, channel_id, content, old_content,
author_id, author_name, guild_id, mine}`: `content` is nil when only
embeds changed; `old_content` / `author_*` are nil when the app did not
have the message loaded (and from older hosts); `guild_id` comes from the
channel.

`UserInfo` = `{id, name, username, global_name, nick, bot}`, where `name`
is what the app shows: the server nickname in the lookup's guild, else
the global display name, else the username. Ids the app does not know are
left out; no network request is ever made for a lookup. Like an HTTP
answer, the `users` hook of a lookup started by a user action carries
its grant.

`MessageInfo` = `{id, channel_id, guild_id, author_id, author_name, content,
timestamp_ms, mine}` (ids are `u64` snowflakes).

### Host imports (module `ferrocord`)

| Import | Signature | Meaning |
|---|---|---|
| `host_call` | `(op: i32, ptr: i32, len: i32) -> i32` | runs operation `op` on the MessagePack input at `ptr`/`len`. `>= 0`: length of the result, which the host keeps; `< 0`: an error code |
| `host_take` | `(ptr: i32, len: i32) -> i32` | copies the pending result (at most `len` bytes) to `ptr`, returns the bytes copied |

| Op | Name | Input | Result |
|---|---|---|---|
| 1 | log | `{level: 0-3, message}` | — |
| 2 | toast | `{text}` | — |
| 3 | get_setting | `{key}` | value or nil |
| 4 | set_setting | `{key, value}` | — |
| 5 | kv_get | `{key}` | bin or nil |
| 6 | kv_set | `{key, value: bin}` | — |
| 7 | kv_delete | `{key}` | — |
| 8 | http_fetch | `{method, url, headers: [[k, v]], body: bin}` | request id (u64) |
| 9 | send_message | `{text}` | — |
| 10 | decorate | `{message_id, decorations: [{kind, text, tooltip}], persist}` (`kind`: `"badge"`, `"line"`, `"highlight"`) | — |
| 11 | clipboard_write | `{text}` | — |
| 12 | composer_insert | `{text}` | — |
| 13 | add_reaction | `{text}` (one Unicode emoji) | — |
| 14 | now_ms | nil | u64 |
| 15 | self_user | nil | `{id, name}` or nil (`read_messages`) |
| 16 | lookup_users | `{user_ids: [u64] (≤ 100), guild_id}` | request id (u64); answer in hook 9 (`read_messages`) |
| 17 | clear_decorations | nil | — (`decorations`) |

| Code | Name | Meaning |
|---|---|---|
| -1 | DENIED | the permission is missing (or the op is not allowed in a transform) |
| -2 | BAD_INPUT | did not decode or failed validation |
| -3 | NOT_USER_ACTION | needs a user action |
| -4 | LIMIT | size, quota or budget exceeded |
| -5 | UNKNOWN_OP | |
| -6 | HOST_NOT_ALLOWED | URL not HTTPS to a listed host |
| -7 | UNAVAILABLE | storage failure |

Plugin logs are shown only with `FERROCORD_PLUGIN_LOG=1` (they may contain
message text); otherwise errors and warnings are logged redacted.

**Versioning.** `api_version` and `fc_abi_version` must both match the
host's. Additive changes (new hooks, ops, event types, fields) keep version
1: plugins ignore what they do not know and the host never calls a hook a
plugin did not ask for, except the lifecycle ones. A breaking change bumps
the version, and older plugins are then refused with a clear message.

## 7. Rust SDK guide

`crates/ferrocord-plugin-sdk` wraps the ABI: implement the hooks you need on
a `Default` type and register it.

```toml
# Cargo.toml
[package]
name = "shout"
version = "1.0.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
ferrocord-plugin-sdk = { git = "https://github.com/FerroApps/Ferrocord" }

[profile.release]
opt-level = "s"
lto = true
codegen-units = 1
panic = "abort"
strip = true
```

```rust
// src/lib.rs
use ferrocord_plugin_sdk::prelude::*;

#[derive(Default)]
struct Shout;

impl Plugin for Shout {
    fn transform(&mut self, input: TransformInput) -> Option<String> {
        input.text.strip_prefix("!shout ").map(str::to_uppercase)
    }

    fn command(&mut self, cmd: CommandInput) {
        if cmd.name == "hello" {
            let _ = host::send_message("Hello!");
        }
    }
}

register_plugin!(Shout);
```

```toml
# plugin.toml
id = "shout"
name = "Shout"
version = "1.0.0"
api_version = 1
permissions = ["transform_outgoing", "send_messages"]

[[commands]]
name = "hello"
description = "Says hello"
```

Build and install:

```sh
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
mkdir -p ~/.config/ferrocord/plugins/shout
cp plugin.toml ~/.config/ferrocord/plugins/shout/
cp target/wasm32-unknown-unknown/release/shout.wasm ~/.config/ferrocord/plugins/shout/plugin.wasm
# or zip both files into shout.ferroplug and use Install from file…
```

Then User Settings → Plugins → Reload plugins, and enable it. To share it,
publish `shout-1.0.0.ferroplug` on your repository's GitHub Releases and
submit it to the community catalog (§1.2).

Host calls are in `ferrocord_plugin_sdk::host` (`toast`, `setting`,
`set_setting`, `kv_get`/`kv_set`/`kv_delete`, `http_fetch`,
`send_message`, `decorate`, `decorate_persistent`, `clear_decorations`,
`clipboard_write`, `composer_insert`, `add_reaction`, `now_ms`,
`self_user`, `lookup_users`, `log`). Override `Plugin::transform_output`
instead of `transform` to return a notice; `Plugin::users` receives
lookup answers. A panic is logged through `log` and then
traps; the host restarts the plugin.

**Testing.** On a native target the host calls go to a recorder, so plugin
logic runs under plain `cargo test`: `host::testing::reply(..)` queues an
answer, `host::testing::take_calls()` returns what was called.

**Examples** (`examples/plugins/`, `build.sh` builds them into
`dist/<id>/`):

| Plugin | Shows |
|---|---|
| `text-replacer` | outgoing transform (`/shrug`, `/tableflip`, `/unflip`, `from=>to` rules), a `/lenny` command that sends, bool and string settings |
| `word-highlighter` | observers (`message_create`, `message_update`, `history`) and decorations, string and choice settings |
| `quote-message` | context-menu actions with `clipboard_write` and `composer_insert` |

CI builds them for `wasm32-unknown-unknown` and `tests/plugins_examples.rs`
drives them through the real app.

## 8. Other languages

Anything that compiles to core wasm and can export the three functions and
`memory` works (C/C++ with clang, Zig, TinyGo, AssemblyScript, ...). You need
a MessagePack library, a bump or real allocator behind `fc_alloc`, and the
two imports. `tests/plugins_sandbox.rs` builds minimal modules straight from
WebAssembly text, which is a compact reference for the calling convention.

## 9. Cost and runtime choice

**Zero plugins enabled costs nothing.** At startup the app does one `stat`
of `plugins/state.json`; when no plugin is enabled there is no wasm engine,
no plugin thread, no subscription and no extra memory
(`tests/plugins_zero_cost.rs` asserts that no engine and no thread exist).
Enabling the first plugin starts one thread and the engine; disabling the
last one stops both.

**wasmi vs wasmtime**, measured with the same host ABI and the
`word-highlighter` example (release builds, x86-64, `message_create` hook
with two settings reads and one decoration):

| | wasmi 2.0 (interpreter) | wasmtime 51 (Cranelift JIT) |
|---|---|---|
| Binary size added (standalone) | **+1.5 MiB** | +10.8 MiB |
| RSS, engine only | +0.2 MiB | +2.1 MiB |
| RSS, 1 plugin | **+1.8 MiB** | +17.2 MiB |
| RSS, 5 plugins | **+4.6 MiB** | +21.2 MiB |
| Load (compile + instantiate), per plugin | **~3 ms** | ~420 ms |
| `message_create` hook, median | 70 µs | 7 µs |

Plugin hooks are short and run off the UI thread, so 70 µs per event is
invisible, while wasmtime's half-second compile per plugin and 17 MiB would
hurt cold start and the 150 MB idle budget. wasmi also has deterministic
fuel metering and needs no JIT memory (W^X-friendly). wasmi is used with
lazy translation (function bodies are validated up front, compiled to its
bytecode on first call).

The numbers for the whole app (release build, mock mode, idle) are in the
pull request that added plugins and are repeated in `README.md`.

## 10. Host internals

| Module | Role |
|---|---|
| `crates/ferrocord-plugin-sdk` | ABI types (shared by host and guest), guest SDK |
| `src/plugins/manifest.rs` | manifest parsing and validation, permissions, settings schema |
| `src/plugins/package.rs` | folder / `.ferroplug` discovery, size caps |
| `src/plugins/install.rs` | package install / upgrade / uninstall (staging, validation, atomic rename) |
| `src/plugins/catalog.rs` | community index: fetch (ETag), parse, sanitise, download + SHA-256 |
| `src/plugins/state.rs` | `state.json`: enabled, grants, setting values |
| `src/plugins/runtime.rs` | wasmi engine, store limits, fuel, the two imports |
| `src/plugins/hostcalls.rs` | every host operation: permission, user-action and limit checks |
| `src/plugins/worker.rs` | the plugin thread, priority + bounded event queues, faults |
| `src/plugins/kv.rs` | per-plugin SQLite store with quotas; persisted decorations |
| `src/app/plugins.rs` | App glue: hook points, Plugins page messages, performing requests |
| `src/ui/plugins.rs` | Plugins page, enable prompt, decorations, menu entries |

The app touches plugins at narrow hook points only: `App::send`
(commands and transform), `on_net` (observers), `switch_view` and history
pages (`channel_switch` / `history`), the message context menu, the message
view (decorations) and the settings screen (the `Plugins` category).

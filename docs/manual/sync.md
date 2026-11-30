# Sync across devices

`helia sync` keeps one project in sync on several devices with no manual
step and no conflicts to resolve. Every file of the tree lives in one
[Loro](https://loro.dev) CRDT document; concurrent edits merge at the
character level, edits made offline merge on reconnect, and git history is
written by one machine, the hub, at quiet points.

| Piece | Where | What it does |
|---|---|---|
| Hub | `helia sync serve`, on a server | The durable copy, the relay between devices, the only history writer, the web app, deploys |
| Replica | `helia sync run`, on each computer | Bridges the document to the plain files of the tree |
| Web app | the hub's URL in a browser | Edit from a phone or tablet: list, search, live editor, new entries, photo upload |
| Emacs | `helia-sync-mode` (clients/emacs/helia-sync.el) | Live buffers merged through the local replica |

Editors, scripts and agents keep editing ordinary files: the replica sees
each change on disk and merges it.

## How changes merge

For every file the replica keeps a *base*: the content the file and the
document last agreed on. A change on disk is merged as an edit from that
base, so it composes with whatever arrived from other devices meanwhile
(a three-way merge done by the CRDT). A change from another device is
written to disk only after any unsynced edit of the same file has been
merged first. Concretely:

- Two devices editing the same file, even the same paragraph, both keep
  their text.
- A `.hel` entry is keyed by its ID, not its path: moving it to another
  directory on one device while it is edited on another keeps both.
- A file deleted on one device while edited on another comes back, with the
  edit.
- Nothing is deleted outright: a file removed remotely goes to
  `.helia/sync/trash/<time>/`. When a device first joins and has a file that
  differs from the hub's, the hub's version wins and the local one is kept in
  `.helia/sync/conflicts/<time>/`.
- Binary files (images, PDFs, larger than 4 MB, or not UTF-8) sync whole, by
  BLAKE3 hash; of two concurrent changes to one binary file, the later wins.
- Every operation is written to `.helia/sync/ops.log` and synced to disk
  before any file is written or anything is sent, so a crash neither loses
  nor duplicates an edit.

What syncs: everything under the root except what `.gitignore` ignores,
`.git/`, `.jj/`, `.helia/`, `output/`, `.store/`, and editor droppings
(`*~`, `#*#`, `.#*`).

## History

Only the hub writes history: after `quiet-secs` (default 300) without edits
it commits the tree (`sync: <devices> (<n> files)`) and, with `push = true`,
pushes. A replica is not a git clone; history commands go to the hub:

| Command | Does |
|---|---|
| `helia history log [PATH] [-n N]` | Recent commits, of the tree or one file |
| `helia history diff [--rev REV] [PATH]` | What a commit changed, or what changed since the last one |
| `helia history commit` | Commit now |
| `helia history label NAME [-m MSG]` | Name the current point (an annotated tag) |
| `helia history restore REV [PATH]` | Write a file (or the tree) as it was at REV; it syncs as an ordinary edit |

## Deploying from the hub

`helia deploy TARGET [--dry-run]` runs the hub's `[deploy]` command for
TARGET in the tree, appending `--dry-run` for a dry run, and prints its
output. The web app offers the same to a paired device: a dry run first,
then the deploy after confirmation.

## Security

- The hub listens on loopback only (`listen` must be a loopback address).
  `tailscale serve` publishes it on the tailnet with HTTPS and sets the
  `Tailscale-User-Login` header, which must be in `allow-logins` on every
  request.
- A replica must present its device token (`helia sync device add NAME`).
  Tokens are stored hashed on the hub; `helia sync device remove NAME`
  revokes one.
- A browser is let in by its tailnet login and an `Origin` equal to `origin`.
  It can edit; history commands and deploys need a device token, which the
  web app keeps after you enter it in its settings.
- The web app's pages carry a strict content security policy: scripts and
  styles only from the hub, with a fresh nonce per page load for the
  editor's stylesheet; no third-party code.
- Photos uploaded from the web app are re-encoded in the browser, which
  drops their metadata (location, camera), and land in `inbox/`.
- Paths received from peers are checked: nothing is written outside the
  tree or into ignored paths.
- The editor socket (`~/.cache/helia/sync/<hash>.sock`) and the device files
  are readable by their owner only.

## Configuration

Nothing here lives in the synced tree; each machine has its own.

`~/.config/helia/sync-server.toml` (hub):

```toml helia:skip
root = "/home/me/notes"                 # a git working copy
listen = "127.0.0.1:8891"
allow-logins = ["me@example.org"]       # tailnet logins allowed in
origin = "https://hub.example.ts.net:8891"
devices = "~/.config/helia/sync-devices.toml"
quiet-secs = 300
push = true
site = "http://hub.example.ts.net:8890" # the private site, for preview links
[deploy]
public = ["tools/deploy.sh"]
collab = ["python3", "tools/deploy-level.py", "collab"]
```

`~/.config/helia/sync.toml` (a computer):

```toml helia:skip
server = "wss://hub.example.ts.net:8891/sync"
device = "laptop"
token-file = "~/.config/helia/sync-token"    # mode 600
root = "~/notes"
```

`helia sync status` asks the hub how many files are in sync and how long
since the last edit.

## Emacs

```elisp
(add-hook 'find-file-hook #'helia-sync-maybe-enable)
```

turns on `helia-sync-mode` for files in a tree with a running replica. The
buffer is sent to the replica after a pause in typing (`helia-sync-idle`)
and on save, together with the text it was based on; the merged result is
shown in place, keeping point. Changes the replica writes are taken in
within `helia-sync-poll` seconds, merged with unsent typing when there is
any. Without a running replica, saving works as usual.

## Setting up the hub

On the server, as the user that will run it:

1. Clone the project to `root`, with a key that can push to its remote.
2. Write `~/.config/helia/sync-server.toml` (above), and any secrets the
   deploy commands need (for example a Cloudflare token in an environment
   file the service reads), mode 600.
3. Start `helia sync serve` (a service), and `tailscale serve --bg
   --https=8891 http://127.0.0.1:8891`.
4. `helia sync device add laptop` for each computer; put each token in that
   computer's token file.

Then on each computer, with the hub holding the latest state of the tree:
start `helia sync run`. It joins on first contact; a file that differs from
the hub's is kept as a conflict copy, so join from a tree no newer than the
hub's.

On a phone or tablet, open the hub's URL, add it to the home screen, and
set the device name (and, for deploys and history, a token) in its
settings.

## Limits

- The web app needs a connection to the hub to start and to upload; it
  keeps its copy of the document between visits and queues edits while
  offline, but does not yet work as an offline app.
- File changes reach other devices in about a second (the file watcher's
  latency); typing in the web app or in `helia-sync-mode` reaches them in
  about a quarter of a second.
- The tree is one document: a fresh device downloads all of it at once
  (about 18 MB for 6000 files).

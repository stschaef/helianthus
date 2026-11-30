# Storage and history

- **Entries and configuration** live in the project directory, under git.
- **The store** (`[project] store`, default `.store/`) holds assets, capture
  snapshots, extern results, widget bundles, PDF exports and remote mirrors,
  each addressed by its BLAKE3 hash. Commit it, except `mirrors/`: that is how
  extern results (a LaTeX diagram, a Python computation) and capture
  snapshots travel to other machines. Git LFS is recommended for objects
  above a configurable size.
- **`helia gc`** removes store objects that no fact references.
- **History is git's.** helia has no versioning of its own. Jujutsu on top of
  git is fully compatible, and is the expected workflow for captures (a
  change ID pins a capture across rebases).

## Assets

`helia.asset("diagram.svg")` resolves a file under an assets root to a
record with its `name`, `url`, `hash`, `mime` and `size`; the build copies it
to `assets/<hash>.<ext>` in the output. Images embed with `#image(..)`, PDFs
with `helia.embed-pdf(asset, page: ..)`.

Handwriting and scanned notes are assets referenced by hash and embedded with
`helia.embed-pdf`; provenance fields (date written, notebook, page) belong
to a `handwriting` kind you define in your project.

## Encryption

Private entries can be stored encrypted at rest, so the git repository and
its remotes hold only ciphertext, while the local build, the daemon, the
language server and Emacs work on the plaintext for whoever holds the key.

An encrypted entry is a file `<id>.hel.age` (the [age](https://age-encryption.org)
format, binary) next to ordinary `.hel` files. Its ID is still the file stem
(`sec-0042.hel.age` is entry `sec-0042`); links, transclusions and queries
refer to it as usual.

```toml
[encryption]
# Who can read encrypted entries (age X25519 public keys).
recipients = ["age1...you", "age1...laptop"]
# Your identity (secret key) file. Never commit it. $HELIA_AGE_IDENTITY wins.
identity = "~/.config/helia/age.key"
```

- `helia encryption keygen --out ~/.config/helia/age.key` creates an identity
  (mode 0600) and prints its public key for `recipients`. Keys from `age-keygen`
  work too (`AGE-SECRET-KEY-1...` lines; comments allowed). Plugin and SSH
  identities are not supported. `$HELIA_AGE_PASSPHRASE` enables a passphrase
  (scrypt) mode: it decrypts passphrase-encrypted files and, when
  `recipients` is empty, `helia encrypt` uses it.
- `helia encrypt ID...` encrypts `<id>.hel` to `<id>.hel.age`, decrypts the file
  it wrote with your identity to verify the round trip, and only then
  deletes the plaintext. It refuses when no identity is available or when
  your identity is not among the recipients. `helia encrypt --marked`
  encrypts every plaintext entry whose metadata says `encrypt: true`
  (`#helia.meta(title: [..], encrypt: true)`).
- `helia decrypt ID --stdout` prints the plaintext. `helia decrypt ID` turns the
  entry back into a plaintext `<id>.hel`. It is the only command that writes
  plaintext to disk.
- `helia encryption status` lists encrypted entries (with titles when your
  identity can decrypt them), says whether the identity works, and warns
  about plaintext copies, plaintext entries marked `encrypt: true`, an
  identity file inside the project that is not gitignored, and output
  directories of profiles that include private entries but are not
  gitignored.
- `helia encryption rekey` re-encrypts every encrypted entry to the current
  `recipients`. It changes nothing unless every entry decrypts. Use it after
  adding or removing a recipient. Removing a recipient does not revoke
  access to old commits: rotate the content that matters.
- `helia hook install pre-commit` installs a git hook that runs
  `helia encryption check --staged`. The hook refuses commits that stage the
  plaintext of an entry marked `encrypt: true`, an age secret key, the
  store's `private/` directory, or store objects derived from encrypted
  entries (it also moves those objects out of the committed store).

Daemon methods: `encryption.status`, `encryption.encrypt`,
`encryption.decrypt`, `encryption.save` and `encryption.rekey`. `entry.get`,
`entry.set` and `entry.source.set` work on encrypted entries unchanged:
`entry.set` edits the decrypted text by syntax tree, keeping its formatting,
and writes it re-encrypted. In Emacs, `helia-crypt.el` (loaded by `helia.el`)
decrypts `.hel.age` files when you visit them, through the daemon or
`helia decrypt --stdout`, and re-encrypts when you save, through
`encryption.save` or `helia encrypt --stdin FILE`, like `epa-file`. Auto-save
and backups are off in those buffers. `helia-find` lists encrypted entries.

### Builds

- With an identity, helia decrypts encrypted entries in memory while scanning.
- Without one (on CI or a public machine), encrypted entries are skipped.
  The build reports one info diagnostic, `I-ENCRYPTED-SKIPPED`, with the
  count. Skipped entries produce no facts and no pages, and links to them
  render as plain text, as links to hidden entries do. If an identity is
  configured but cannot decrypt a file, the build reports `E-DECRYPT`,
  naming the file.
- **An encrypted entry is always private**, whatever its `visibility`
  says. Its pages, facts, search documents, calendar events, graph nodes and
  table-of-contents lines appear only in profiles whose visibilities include
  `private`. A public build produces byte-identical output with or without
  the identity (tested).
- An entry that is not encrypted cannot import from, or read the source of,
  an encrypted entry (`E-ENCRYPTED-IMPORT`). Otherwise an exported value
  could carry secret text into a public page. Encrypted entries may import
  from each other and from anything else.

### The store

Extern results (a LaTeX rendering, a data extern's JSON, a chunk's output),
`asset` extern outputs and PDF exports computed from an encrypted entry
would otherwise land in the committed store, in plaintext. helia keeps them
out: after every build (and PDF export) it moves those objects and their
keys to `<store>/private/`, which the store's `.gitignore` excludes. Reads
fall back to `private/`, so nothing is recomputed locally. Another machine
with the key recomputes them once. The pre-commit check catches objects
that reach the committed store between builds, for example from an editor
preview. `helia gc` does not clean `private/`. Delete that directory to drop
the cache.

### Threat model

- **Protected:** entry contents (text, titles, metadata, tags, links,
  facts) at rest in git, in its remotes and forges, and in backups of the
  repository, against anyone without a recipient's identity.
- **Not protected:** a compromised local machine or account. The identity
  file, decrypted buffers, the daemon's memory, and the private profile's
  output directory (plaintext HTML) all live there. A daemon served over
  HTTP answers `entry.get` with decrypted text to anyone who can reach the
  port, so keep it on localhost. `encryption.decrypt` needs `--allow-edit`
  over HTTP.
- **What leaks:** file names and therefore entry IDs, which ones are
  encrypted, ciphertext sizes (roughly the plaintext size), commit times and
  history, and the existence of links from plaintext entries (the link
  target ID is in the plaintext entry). Choose opaque IDs for sensitive
  entries. Store objects shared by an encrypted and a public entry (the same
  formula, say) move to `private/` too, and a second machine recomputes
  them.
- **Your responsibility:** keep identity files outside the project or
  gitignored (`helia encryption status` warns), keep private output
  directories gitignored, install the pre-commit hook, and remember that
  tangled literate files (`helia tangle`) and `helia decrypt` without `--stdout`
  write plaintext on purpose.

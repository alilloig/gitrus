# Gitrus

Decentralized git hosting on Walrus + Sui.

Gitrus is a git remote helper that stores git objects (packfiles) on [Walrus](https://walrus.xyz) decentralized storage and tracks refs/metadata on the [Sui](https://sui.io) blockchain. Standard git clients work out of the box — no patches, no plugins, just `git push` and `git clone` with a `walrus://` URL.

<p align="center">
  <img src="gitrus.png" alt="Gitrus mascot" width="300" />
</p>

## TL;DR — Quick Start

```bash
# Prerequisites: git, Rust toolchain, Sui CLI (testnet, with SUI tokens), Walrus CLI (with WAL tokens)

# Build & install
cargo build --release
cp target/release/git-remote-walrus ~/.local/bin/   # must be on PATH
cp target/release/gitrus ~/.local/bin/

# Configure (set your deployed package ID)
gitrus config set sui.package_id 0x<PACKAGE_ID>

# Create a repo on Sui
gitrus init my-project
# → outputs 0x<REPO_ID>

# Push an existing git repo
cd /path/to/your/git/repo
git remote add walrus walrus://0x<REPO_ID>
git push walrus main

# Clone (from another machine or directory)
git clone walrus://0x<REPO_ID> my-clone
```

## How It Works

### Architecture Overview

```
┌──────────┐         ┌─────────────────────┐         ┌──────────────┐
│          │  stdin/  │                     │  HTTP    │              │
│   git    │◄───────►│  git-remote-walrus  │◄───────►│    Walrus    │
│  client  │  stdout  │   (remote helper)   │  PUT/GET │  (blob store)│
│          │         │                     │         │              │
└──────────┘         └────────┬────────────┘         └──────────────┘
                              │
                              │ sui client call
                              ▼
                     ┌──────────────────┐
                     │       Sui        │
                     │  (refs + packs   │
                     │   metadata)      │
                     └──────────────────┘
```

The **staging repo** is the key design decision. Instead of implementing packfile creation in Rust, Gitrus maintains a bare git repo at `~/.gitrus/staging/<repo-id>/` that mirrors the remote state. All object/pack operations are delegated to git itself via subprocess calls (`git fast-import`, `git fast-export`, `git repack`). This pattern comes directly from git's own test remote helper (`t/t5801/git-remote-testgit`).

### Push Flow (`export` command)

1. Git sends a fast-import stream on stdin
2. Stream is piped to `git fast-import` on the staging repo
3. Refs are compared before/after to detect changes
4. `git repack -ad` produces `.pack` + `.idx` files
5. New packs are uploaded to Walrus (returns blob IDs)
6. Packs are registered and refs updated on Sui (CAS for concurrent push safety)
7. `ok <ref>` is reported back to git for each updated ref

### Clone/Fetch Flow (`import` command)

1. Pack list and refs are read from Sui
2. For each pack not already cached: `.pack` + `.idx` are downloaded from Walrus
3. Packs are installed into the staging repo and refs are set
4. `git fast-export --all` streams objects from the staging repo
5. Refs are renamed to the tracking namespace `refs/walrus/<remote>/heads/*`
6. Stream is output to git with `feature done` / `done` framing

## Project Structure

```
gitrus/
├── Cargo.toml                      # Workspace root
├── crates/
│   ├── gitrus-core/                # Shared library
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── config.rs           # ~/.gitrus/config.toml management
│   │       ├── walrus.rs           # Walrus HTTP client (reqwest)
│   │       ├── sui.rs              # Sui interaction via CLI subprocess
│   │       └── staging.rs          # Staging bare repo management
│   ├── gitrus-remote/              # git-remote-walrus binary
│   │   └── src/
│   │       ├── main.rs             # stdin/stdout protocol dispatch
│   │       ├── capabilities.rs     # import/export/refspec capabilities
│   │       ├── list.rs             # list refs (reads from Sui)
│   │       ├── import.rs           # clone/fetch pipeline
│   │       └── export.rs           # push pipeline
│   └── gitrus-cli/                 # gitrus management CLI
│       └── src/
│           ├── main.rs             # clap command dispatch
│           ├── init.rs             # create repo on Sui
│           ├── list.rs             # list owned repos
│           └── info.rs             # show repo details
├── move/
│   └── gitrus/
│       ├── Move.toml
│       └── sources/
│           ├── repository.move     # Repository object + ref storage
│           └── packs.move          # Pack registration + manifest
└── gitrus.png                      # Project mascot
```

## Configuration

Config file: `~/.gitrus/config.toml`

```toml
[walrus]
aggregator_url = "https://aggregator.walrus-testnet.walrus.space"
publisher_url = "https://publisher.walrus-testnet.walrus.space"

[sui]
network = "testnet"
package_id = "0x<YOUR_PACKAGE_ID>"
```

| Key | Description | Default |
|-----|-------------|---------|
| `walrus.aggregator_url` | Walrus read endpoint | `https://aggregator.walrus-testnet.walrus.space` |
| `walrus.publisher_url` | Walrus write endpoint | `https://publisher.walrus-testnet.walrus.space` |
| `sui.network` | Sui network | `testnet` |
| `sui.package_id` | Deployed Move package ID | *(must be set)* |

## CLI Reference

| Command | Description |
|---------|-------------|
| `gitrus init <name>` | Create a new repository on Sui (outputs the repo object ID) |
| `gitrus init <name> --default-branch <branch>` | Create repo with a custom default branch |
| `gitrus list` | List repositories owned by the active Sui wallet |
| `gitrus info <repo-id>` | Show repository details (name, owner, refs, packs) |
| `gitrus config show` | Print current configuration |
| `gitrus config set <key> <value>` | Set a configuration value |

## Move Contracts (On-Chain)

The Sui Move contracts define the on-chain data model:

**`Repository`** — the top-level object, transferred to the creator's address:
- `name`: repository name
- `owner`: address (enforces single-owner push)
- `default_branch`: e.g. `refs/heads/main`
- `refs`: `Table<String, RefEntry>` — branch/tag name to commit pointer
- `packs`: `Table<u64, PackRef>` — sequence number to pack metadata
- `pack_count`: auto-incrementing pack sequence
- `manifest_blob_id`: optional Walrus blob ID for the pack manifest

**`RefEntry`** — a git reference:
- `oid`: `vector<u8>` — 20-byte SHA-1 object ID
- `commit_blob_id`: `u256` — Walrus blob ID of the pack containing this commit

**`PackRef`** — a registered packfile:
- `pack_blob_id`: `u256` — Walrus blob ID of the `.pack` file
- `idx_blob_id`: `u256` — Walrus blob ID of the `.idx` file
- `num_objects`: `u64` — number of objects in the pack

Ref updates use **compare-and-swap (CAS)**: the caller must provide the current `oid` to update a ref, preventing concurrent push conflicts. Force-push bypasses the CAS check.

## Prerequisites

- **Rust toolchain** (edition 2021)
- **Git** on PATH
- **Sui CLI** configured for testnet (`sui client`)
- **Walrus CLI** (for token management)
- **SUI tokens** for gas — available from the [testnet faucet](https://docs.sui.io/guides/developer/getting-started/get-coins)
- **WAL tokens** for Walrus storage

## Current Limitations

- **Public repos only** — all Walrus blobs are publicly readable
- **Single-owner push** — only the repo creator can push (enforced on-chain)
- **Testnet only** — not yet tested on mainnet
- **No garbage collection** — orphaned Walrus blobs from failed pushes are not cleaned up
- **Requires `git` on PATH** — the staging repo pattern delegates all object operations to git
- **Requires `sui` CLI on PATH** — all Sui interactions go through `sui client call`

## License

TBD

# Gitrus: Git on Walrus — MVP Design Document

## 1. Problem Statement

There is no decentralized, censorship-resistant alternative to centralized git hosting services (GitHub, GitLab, Bitbucket). If a centralized provider goes down, changes policies, or censors a repository, the hosted code becomes inaccessible (even though git itself is distributed, the "source of truth" remote is centralized).

**Gitrus** is a git storage backend that uses [Walrus](https://walrus.xyz) (decentralized blob storage on Sui) as the remote object store and the [Sui blockchain](https://sui.io) as the metadata/ref registry. Standard git clients interact with Gitrus repositories using a custom remote helper, requiring zero changes to git itself.

### Why This Combination Works

| Git Concept | Walrus/Sui Primitive | Fit |
|---|---|---|
| Content-addressable objects (SHA-1/SHA-256) | Content-addressable blobs (blob ID = hash of content) | Natural 1:1 mapping |
| Immutable objects (blobs, trees, commits, tags) | Immutable blobs (cannot be modified after PoA) | Perfect alignment |
| Refs (branches, tags) — mutable pointers | Sui on-chain objects — mutable, programmable | Natural fit for mutable state |
| Packfiles (compressed object bundles) | Quilt (batch storage for small blobs, up to 666 per unit) | Cost optimization |
| Repository metadata | Sui Move objects | Programmable access control |

---

## 2. MVP Scope

### In Scope

- **Custom git remote helper** (`git-remote-walrus`) enabling `git clone walrus://<repo-id>`, `git fetch`, `git push`
- **Object storage on Walrus**: git blobs, trees, commits, and tags stored as Walrus blobs
- **Ref storage on Sui**: branches and tags stored as Sui Move objects
- **Repository registry on Sui**: Move smart contract for creating and discovering repositories
- **Public repositories only** (Walrus blobs are public by default)
- **Single-user push** (repository owner pushes; anyone can clone/fetch)
- **CLI workflow only** (no web UI)
- **Testnet deployment** for development and validation

### Out of Scope (Post-MVP)

- Private/encrypted repositories (requires Seal integration)
- Multi-user write access / collaborator permissions
- Pull requests, issues, code review (social features)
- Web UI or repository browser
- Forking
- Git LFS support
- Shallow clones and partial clones
- Signed commits/tags verification on-chain
- Repository mirroring from GitHub/GitLab
- CI/CD integration
- SuiNS human-readable repository names
- Garbage collection / repacking on Walrus
- Git submodules across Walrus repositories

---

## 3. User Personas and Primary Use Cases

### Persona 1: Developer (Repository Owner)

A developer who wants to host a git repository on decentralized infrastructure.

- **UC1**: Create a new repository → `gitrus init my-project`
- **UC2**: Push code → `git push walrus://0x<repo-object-id> main`
- **UC3**: Add the remote once → `git remote add walrus walrus://0x<repo-object-id>`
- **UC4**: Push updates → `git push walrus main`

### Persona 2: Consumer (Read-Only User)

A developer who wants to clone or fetch from a decentralized repository.

- **UC5**: Clone a repository → `git clone walrus://0x<repo-object-id> my-project`
- **UC6**: Fetch updates → `git fetch walrus`
- **UC7**: Browse history → standard `git log`, `git show`, etc. (local after clone)

### Persona 3: Archiver

A user who wants to permanently preserve a repository on censorship-resistant storage.

- **UC8**: Push an existing repo as a permanent archive

---

## 4. System Architecture

```
┌─────────────────────────────────────────────────────────────────┐
│                        Developer Machine                        │
│                                                                 │
│  ┌──────────┐     ┌──────────────────────┐                      │
│  │   git    │────▶│  git-remote-walrus   │                      │
│  │  client  │◀────│  (remote helper)     │                      │
│  └──────────┘     └──────┬───────┬───────┘                      │
│                          │       │                              │
└──────────────────────────┼───────┼──────────────────────────────┘
                           │       │
              Walrus HTTP  │       │  Sui RPC
              API (blobs)  │       │  (refs + metadata)
                           │       │
         ┌─────────────────▼──┐  ┌─▼─────────────────────┐
         │   Walrus Network   │  │    Sui Blockchain      │
         │                    │  │                         │
         │  ┌──────────────┐  │  │  ┌──────────────────┐  │
         │  │ Git Objects  │  │  │  │  Repo Registry   │  │
         │  │ (blobs,trees │  │  │  │  (Move objects)  │  │
         │  │  commits,    │  │  │  ├──────────────────┤  │
         │  │  tags, packs)│  │  │  │  Ref Store       │  │
         │  └──────────────┘  │  │  │  (branches/tags  │  │
         │                    │  │  │   as Move objs)  │  │
         │  ┌──────────────┐  │  │  └──────────────────┘  │
         │  │ Quilts       │  │  │                         │
         │  │ (batched     │  │  └─────────────────────────┘
         │  │  small objs) │  │
         │  └──────────────┘  │
         │                    │
         └────────────────────┘
```

### Component Breakdown

#### 4.1 `git-remote-walrus` (Remote Helper Binary)

**Language**: Rust

**Rationale**: The git source in this repository includes Rust bindings (`contrib/libgit-rs/`, `contrib/libgit-sys/`), and a root `Cargo.toml` for the `gitcore` crate. Rust provides memory safety, good async I/O for network calls, and access to Sui/Walrus SDKs (or HTTP clients). The remote helper is a standalone binary that git invokes automatically when it encounters a `walrus://` URL.

**Responsibilities**:
- Translate git fetch/push protocol into Walrus blob reads/writes and Sui ref updates
- Pack/unpack git objects for efficient Walrus storage
- Manage local caching of Walrus blob IDs for objects already uploaded
- Handle the git remote helper protocol (`capabilities`, `list`, `fetch`, `push`)

**Git Remote Helper Protocol** (from `Documentation/gitremote-helpers.adoc` in the git source):

```
git ──stdin──▶ git-remote-walrus ──stdout──▶ git

Commands the helper must support:
  capabilities        → declare supported operations
  list [for-push]     → list refs on remote
  fetch <sha1> <name> → download objects for the given ref
  push <refspec>      → upload objects and update ref
```

For the MVP, the helper implements the **import/export** interface (using git fast-import/fast-export format) rather than the lower-level fetch/push-with-packfile interface. This is simpler to implement:

```
capabilities:
  import
  export
  refspec refs/heads/*:refs/walrus/*/heads/*
  refspec refs/tags/*:refs/walrus/*/tags/*

import <ref>  → output fast-import stream from Walrus objects
export        → read fast-export stream, store objects to Walrus
```

#### 4.2 Move Smart Contracts (On-Chain)

**Package**: `gitrus`

Two primary modules:

**`repository.move`** — Repository registry
```
struct Repository has key, store {
    id: UID,
    name: String,
    description: String,
    owner: address,
    default_branch: String,
    created_at: u64,
}
```

**`refs.move`** — Ref storage
```
struct Ref has key, store {
    id: UID,
    repo_id: ID,           // parent repository
    name: String,           // "refs/heads/main", "refs/tags/v1.0"
    target_oid: vector<u8>, // 20-byte SHA-1 (or 32-byte SHA-256) commit OID
    target_blob_id: u256,   // Walrus blob ID of the commit object
    is_symbolic: bool,
    symbolic_target: Option<String>,
}
```

**`object_index.move`** — Object-to-blob mapping (optional optimization)
```
struct ObjectIndex has key, store {
    id: UID,
    repo_id: ID,
    // Dynamic fields: git_oid → walrus_blob_id mapping
}
```

#### 4.3 Walrus Blob Storage

Git objects are stored as Walrus blobs. The storage strategy depends on object type and size:

| Object Type | Typical Size | Storage Strategy |
|---|---|---|
| Blob (file content) | 1 B – 13 GB | Individual Walrus blob (large); Quilt patch (small) |
| Tree (directory) | 50 B – 50 KB | Quilt patch (batched with other small objects) |
| Commit | 200 B – 2 KB | Quilt patch |
| Tag (annotated) | 200 B – 5 KB | Quilt patch |
| Packfile | Variable | Individual Walrus blob (for bulk transfer optimization) |

---

## 5. Data Model

### 5.1 Git Object ↔ Walrus Blob Mapping

Each git object is stored as a Walrus blob with a simple envelope format:

```
┌────────────────────────────────────────────────┐
│  Gitrus Object Envelope                        │
├────────────────────────────────────────────────┤
│  Magic: "GRUS" (4 bytes)                       │
│  Version: u8 (1 byte)                          │
│  Object Type: u8 (1=commit, 2=tree,            │
│                    3=blob, 4=tag)               │
│  Git OID: 20 bytes (SHA-1) or 32 bytes (SHA-256)│
│  Uncompressed Size: u64 (8 bytes)              │
│  Payload: raw git object content (uncompressed)│
└────────────────────────────────────────────────┘
```

**Why an envelope instead of raw git object bytes?**
- Walrus blob IDs are not the same as git object IDs (different hash algorithms)
- The envelope embeds the git OID so we can verify integrity on read
- Type tag enables efficient filtering without parsing git object format
- Version field enables future format evolution

**Alternative (simpler)**: Store the raw git object bytes (the `<type> <size>\0<content>` format). The git OID is deterministically computable from the content, so we don't strictly need to embed it. The envelope adds a small overhead but simplifies the read path.

**MVP Decision**: Use raw git object format (no envelope). The git OID → Walrus blob ID mapping is maintained in the on-chain ObjectIndex. This keeps objects byte-compatible with git and avoids format versioning concerns in the MVP.

### 5.2 Object Index

The mapping from git OID to Walrus blob ID is critical. Two storage options:

**Option A: On-Chain Dynamic Fields (MVP)**
```
ObjectIndex {
    repo_id: ID,
    // Dynamic fields keyed by git OID (vector<u8>)
    // Value: WalrusObjectRef { blob_id: u256, object_type: u8, size: u64 }
}
```
- Pros: Queryable, persistent, no separate service
- Cons: Gas cost per object, ~$0.01-0.05 per dynamic field creation on mainnet

**Option B: Manifest Blob on Walrus**
Store a manifest file (JSON/binary) on Walrus that maps OID → blob ID for all objects. Update the manifest blob ID in the Sui repo object on each push.
- Pros: Cheaper for bulk operations, no per-object gas cost
- Cons: Must download entire manifest to resolve any OID; grows linearly

**Option C: Packfile on Walrus + Pack Index on Walrus**
Store objects in git packfile format on Walrus. Store the corresponding `.idx` file as a separate Walrus blob. The pack blob ID and index blob ID are registered on-chain.
- Pros: Leverages git's native format, efficient for clone/fetch
- Cons: More complex push logic, requires re-packing

**MVP Decision**: Use **Option C (Packfile approach)** as the primary strategy, with **Option B (Manifest)** as a lightweight index for OID→pack lookups.

Rationale:
- Clone/fetch performance is critical for usability
- Packfiles are what git natively produces during push and expects during fetch
- The pack index enables efficient single-object lookups when needed
- A lightweight manifest maps OID → (pack_blob_id, offset) for random access

### 5.3 Repository State On-Chain

```
┌─────────────────────────────────────────────────┐
│  Repository (Sui Object)                         │
├─────────────────────────────────────────────────┤
│  id: UID                                         │
│  name: String                                    │
│  owner: address                                  │
│  default_branch: String ("main")                 │
│  pack_sequence: u64 (monotonic counter)          │
│                                                  │
│  Dynamic Fields:                                 │
│    "refs/heads/main"    → RefEntry { oid, ... }  │
│    "refs/heads/dev"     → RefEntry { oid, ... }  │
│    "refs/tags/v1.0"     → RefEntry { oid, ... }  │
│    "pack:0"             → PackRef { walrus_blob_id, │
│                            idx_blob_id, objects } │
│    "pack:1"             → PackRef { ... }        │
│    "manifest"           → ManifestRef {          │
│                            walrus_blob_id }      │
└─────────────────────────────────────────────────┘
```

```move
struct RefEntry has store, drop, copy {
    oid: vector<u8>,           // 20-byte git SHA-1
    commit_blob_id: u256,      // Walrus blob ID of commit object (for fast access)
}

struct PackRef has store, drop, copy {
    pack_blob_id: u256,        // Walrus blob ID of .pack file
    idx_blob_id: u256,         // Walrus blob ID of .idx file
    num_objects: u64,
    total_size: u64,
}

struct ManifestRef has store, drop, copy {
    blob_id: u256,             // Walrus blob ID of OID→location manifest
}
```

### 5.4 Manifest Format

A binary file stored on Walrus that enables OID → pack location lookups:

```
┌──────────────────────────────────────────────┐
│  Gitrus Manifest                              │
├──────────────────────────────────────────────┤
│  Magic: "GRSM" (4 bytes)                     │
│  Version: u8                                  │
│  Num Entries: u64                              │
│  Entries (sorted by OID):                     │
│    ┌───────────────────────────────────────┐  │
│    │  OID: 20 bytes                        │  │
│    │  Pack Sequence: u64                   │  │
│    │  Offset in Pack: u64                  │  │
│    │  Object Type: u8                      │  │
│    │  Uncompressed Size: u64               │  │
│    └───────────────────────────────────────┘  │
│  ... repeated for all objects                 │
│  Fanout Table: 256 × u64 (for binary search) │
└──────────────────────────────────────────────┘
```

---

## 6. Core Workflows

### 6.1 Repository Creation

```
Developer                  git-remote-walrus           Sui              Walrus
    │                            │                      │                  │
    │  gitrus init my-project    │                      │                  │
    │───────────────────────────▶│                      │                  │
    │                            │  create_repository() │                  │
    │                            │─────────────────────▶│                  │
    │                            │   Repository object  │                  │
    │                            │◀─────────────────────│                  │
    │                            │  add default ref     │                  │
    │                            │  "refs/heads/main"   │                  │
    │                            │─────────────────────▶│                  │
    │  repo-id: 0xABC...         │                      │                  │
    │◀───────────────────────────│                      │                  │
```

The `gitrus` CLI (separate from the remote helper) calls a Move function to create the Repository object on Sui. The output is the Sui object ID which becomes the repository identifier used in `walrus://` URLs.

### 6.2 Push Flow

```
Developer                git           git-remote-walrus       Walrus        Sui
    │                     │                   │                   │            │
    │  git push walrus    │                   │                   │            │
    │────────────────────▶│                   │                   │            │
    │                     │  capabilities?    │                   │            │
    │                     │──────────────────▶│                   │            │
    │                     │  import/export    │                   │            │
    │                     │◀─────────────────│                   │            │
    │                     │  list for-push    │                   │            │
    │                     │──────────────────▶│                   │            │
    │                     │                   │  read refs from   │            │
    │                     │                   │  Sui dynamic flds │            │
    │                     │                   │──────────────────────────────▶│
    │                     │                   │  RefEntry[]       │            │
    │                     │                   │◀──────────────────────────────│
    │                     │  ref list         │                   │            │
    │                     │◀─────────────────│                   │            │
    │                     │                   │                   │            │
    │                     │  export (fast-    │                   │            │
    │                     │  export stream)   │                   │            │
    │                     │──────────────────▶│                   │            │
    │                     │                   │                   │            │
    │                     │                   │  1. Parse stream  │            │
    │                     │                   │  2. Build packfile│            │
    │                     │                   │  3. Build .idx    │            │
    │                     │                   │  4. Build manifest│            │
    │                     │                   │                   │            │
    │                     │                   │  PUT /v1/blobs    │            │
    │                     │                   │  (packfile)       │            │
    │                     │                   │──────────────────▶│            │
    │                     │                   │  pack_blob_id     │            │
    │                     │                   │◀─────────────────│            │
    │                     │                   │                   │            │
    │                     │                   │  PUT /v1/blobs    │            │
    │                     │                   │  (.idx file)      │            │
    │                     │                   │──────────────────▶│            │
    │                     │                   │  idx_blob_id      │            │
    │                     │                   │◀─────────────────│            │
    │                     │                   │                   │            │
    │                     │                   │  PUT /v1/blobs    │            │
    │                     │                   │  (manifest)       │            │
    │                     │                   │──────────────────▶│            │
    │                     │                   │  manifest_blob_id │            │
    │                     │                   │◀─────────────────│            │
    │                     │                   │                   │            │
    │                     │                   │  update_refs()    │            │
    │                     │                   │  add_pack()       │            │
    │                     │                   │  set_manifest()   │            │
    │                     │                   │──────────────────────────────▶│
    │                     │                   │  tx digest        │            │
    │                     │                   │◀──────────────────────────────│
    │                     │                   │                   │            │
    │                     │  ok refs/heads/   │                   │            │
    │                     │  main             │                   │            │
    │                     │◀─────────────────│                   │            │
    │  push complete      │                   │                   │            │
    │◀────────────────────│                   │                   │            │
```

**Key implementation details**:

1. The remote helper receives a fast-export stream from git containing all new objects and ref updates
2. It packs all new objects into a single git packfile (using libgit2 or a Rust git library like `gix`)
3. Generates the corresponding `.idx` file
4. Merges the new object entries into the existing manifest (downloading the old manifest first if it exists)
5. Uploads all three artifacts to Walrus via HTTP API
6. Updates refs and pack/manifest metadata on Sui in a single Programmable Transaction Block (PTB)
7. The PTB is atomic — either all ref updates succeed or none do

### 6.3 Clone/Fetch Flow

```
Developer                git           git-remote-walrus       Walrus        Sui
    │                     │                   │                   │            │
    │  git clone          │                   │                   │            │
    │  walrus://0xABC     │                   │                   │            │
    │────────────────────▶│                   │                   │            │
    │                     │  capabilities?    │                   │            │
    │                     │──────────────────▶│                   │            │
    │                     │  import/export    │                   │            │
    │                     │◀─────────────────│                   │            │
    │                     │  list             │                   │            │
    │                     │──────────────────▶│                   │            │
    │                     │                   │  read refs        │            │
    │                     │                   │──────────────────────────────▶│
    │                     │                   │  RefEntry[]       │            │
    │                     │                   │◀──────────────────────────────│
    │                     │  ref list         │                   │            │
    │                     │◀─────────────────│                   │            │
    │                     │                   │                   │            │
    │                     │  import           │                   │            │
    │                     │  refs/heads/main  │                   │            │
    │                     │──────────────────▶│                   │            │
    │                     │                   │  read PackRef[]   │            │
    │                     │                   │──────────────────────────────▶│
    │                     │                   │                   │            │
    │                     │                   │  GET /v1/blobs/   │            │
    │                     │                   │  <pack_blob_id>   │            │
    │                     │                   │──────────────────▶│            │
    │                     │                   │  packfile bytes   │            │
    │                     │                   │◀─────────────────│            │
    │                     │                   │                   │            │
    │                     │                   │  Unpack objects,  │            │
    │                     │                   │  emit fast-import │            │
    │                     │                   │  stream           │            │
    │                     │                   │                   │            │
    │                     │  fast-import      │                   │            │
    │                     │  stream           │                   │            │
    │                     │◀─────────────────│                   │            │
    │                     │                   │                   │            │
    │  clone complete     │                   │                   │            │
    │◀────────────────────│                   │                   │            │
```

**Fetch optimization**: When fetching (not initial clone), the remote helper:
1. Reads the manifest from Walrus
2. Compares local objects with manifest to identify which packs contain needed objects
3. Downloads only the required pack(s)
4. Extracts only needed objects from downloaded packs using the `.idx` file

For MVP, full pack download is acceptable since pack sizes will be small.

### 6.4 History Browsing

After clone/fetch, all git history operations (`git log`, `git diff`, `git blame`, etc.) work locally with zero network calls. This is a fundamental property of git's distributed model — once objects are fetched, the full history is local.

---

## 7. API / Interface Design

### 7.1 Git Remote Helper Commands

The `git-remote-walrus` binary implements the git remote helper protocol:

| Command | Description |
|---|---|
| `capabilities` | Returns `import`, `export`, `refspec` lines |
| `list` | Lists all refs by reading Sui dynamic fields |
| `list for-push` | Same as `list` but for push context |
| `import <ref>` | Downloads objects from Walrus, outputs fast-import stream |
| `export` | Reads fast-export stream, uploads to Walrus, updates Sui refs |

### 7.2 `gitrus` CLI Commands

A separate CLI tool for repository management (not handled by git itself):

| Command | Description |
|---|---|
| `gitrus init <name>` | Create a new repository on Sui |
| `gitrus list` | List repositories owned by the active Sui address |
| `gitrus info <repo-id>` | Show repository metadata and ref summary |
| `gitrus delete <repo-id>` | Delete a repository (mark as archived) |
| `gitrus config` | Configure Walrus publisher/aggregator URLs, Sui RPC, wallet |

### 7.3 Move Entry Functions

```move
// repository.move
public entry fun create_repository(
    name: String,
    description: String,
    default_branch: String,
    ctx: &mut TxContext,
);

public entry fun delete_repository(
    repo: Repository,
    ctx: &mut TxContext,
);

// refs.move
public entry fun update_ref(
    repo: &mut Repository,
    ref_name: String,
    old_oid: vector<u8>,    // for compare-and-swap
    new_oid: vector<u8>,
    commit_blob_id: u256,
    ctx: &mut TxContext,
);

public entry fun delete_ref(
    repo: &mut Repository,
    ref_name: String,
    ctx: &mut TxContext,
);

// packs.move
public entry fun register_pack(
    repo: &mut Repository,
    pack_blob_id: u256,
    idx_blob_id: u256,
    num_objects: u64,
    total_size: u64,
    ctx: &mut TxContext,
);

public entry fun update_manifest(
    repo: &mut Repository,
    manifest_blob_id: u256,
    ctx: &mut TxContext,
);
```

### 7.4 Walrus HTTP API Usage

| Operation | Walrus API | Details |
|---|---|---|
| Store packfile | `PUT /v1/blobs?epochs=52&permanent=true` | Permanent storage for immutable packs |
| Store index | `PUT /v1/blobs?epochs=52&permanent=true` | Same as packfile |
| Store manifest | `PUT /v1/blobs?epochs=52&deletable=true` | Deletable — replaced on each push |
| Read packfile | `GET /v1/blobs/<blob_id>` | Download full pack for clone/fetch |
| Read index | `GET /v1/blobs/<blob_id>` | Download .idx for selective object access |
| Read manifest | `GET /v1/blobs/<blob_id>` | Download manifest for OID resolution |

---

## 8. Security, Consistency, and Access Control

### 8.1 Authentication & Authorization

**MVP model**: Sui wallet-based identity.

- **Push authorization**: The `update_ref` Move function checks `ctx.sender() == repo.owner`. Only the repository owner can update refs or register packs.
- **Read authorization**: None required. All Walrus blobs are public. Anyone can clone.
- **Wallet integration**: The `git-remote-walrus` helper reads Sui wallet configuration from `~/.sui/sui_config/` or a `gitrus`-specific config file.

**No passwords or SSH keys** — identity is a Sui address, authentication is transaction signing.

### 8.2 Integrity

- **Object integrity**: Git objects are verified by their SHA-1/SHA-256 hash on read. Corruption is detected by git locally.
- **Walrus integrity**: Walrus verifies blob content against blob ID on read. Incorrectly encoded blobs generate on-chain inconsistency proofs.
- **Double verification**: Objects are verified by both git (OID check) and Walrus (blob ID check).
- **Ref integrity**: `update_ref` uses compare-and-swap (`old_oid` parameter) to prevent lost updates. If the ref has changed since the client last read it, the update fails.

### 8.3 Consistency

- **Ref atomicity**: All ref updates for a push happen in a single Sui PTB. Either all refs update or none do.
- **Pack-before-ref**: The push flow uploads blobs to Walrus first (waiting for certification/PoA), then updates refs on Sui. This ensures refs never point to unavailable objects.
- **Eventual consistency on Walrus**: After `PUT`, a blob may take a few seconds to reach PoA. The remote helper should poll or wait for the `BlobCertified` event before updating refs.
- **Sui finality**: Sui transactions reach finality in ~400ms. Ref updates are fast and final.

### 8.4 Threat Model (MVP)

| Threat | Mitigation |
|---|---|
| Blob corruption on Walrus | Git OID verification on client; Walrus inconsistency proofs |
| Unauthorized push | Move-level `sender == owner` check |
| Ref tampering | Sui transaction signing; on-chain state is authoritative |
| Data unavailability | Walrus erasure coding; survives 2/3 node failures |
| Censorship | Decentralized storage; no single point of control |
| Replay attacks on push | Compare-and-swap on ref updates |

---

## 9. Performance and Storage Tradeoffs

### 9.1 Storage Cost Analysis

**Walrus costs** (estimates based on current documentation):

| Component | Typical Size | Cost Factor |
|---|---|---|
| Small repo pack (100 commits) | ~1 MB | Encoded: ~5 MB + metadata overhead |
| Medium repo pack (10K commits) | ~50 MB | Encoded: ~250 MB |
| Manifest (10K objects) | ~400 KB | Minimal |
| Pack index (.idx) | ~300 KB | Minimal |

**Sui costs**: Dynamic field creation ~$0.01 per field. A repo with 10 branches and 5 tags = ~$0.15 for refs. Pack registration adds ~$0.03 per pack.

**Cost optimization**:
- Permanent packs avoid re-payment for existing data
- Deletable manifests can be replaced cheaply (reclaim storage resources)
- Batching ref updates in a single PTB reduces gas

### 9.2 Performance Characteristics

| Operation | Expected Latency | Bottleneck |
|---|---|---|
| `gitrus init` | ~1s | Sui transaction finality |
| `git push` (small, <1MB) | 5-15s | Walrus blob certification + Sui tx |
| `git push` (medium, ~50MB) | 30-60s | Walrus upload + certification |
| `git clone` (small, <1MB) | 3-8s | Walrus blob download |
| `git clone` (medium, ~50MB) | 15-30s | Walrus blob download |
| `git fetch` (incremental) | 3-10s | Download only new pack(s) |
| `list refs` | <1s | Sui RPC query |

### 9.3 MVP Simplifications

1. **No delta optimization across pushes**: Each push creates a new packfile. Objects may be duplicated across packs. Acceptable for MVP; deduplication/repacking is post-MVP.
2. **Full pack download on fetch**: No partial pack reads. Download entire pack even if only a few objects are needed. Acceptable for small repos.
3. **Manifest replacement on every push**: The entire manifest is rebuilt and re-uploaded. Acceptable for repos with <100K objects.
4. **No local Walrus blob cache**: Each clone downloads from Walrus fresh. OS-level HTTP caching may help.

---

## 10. Risks, Unknowns, and Technical Spikes

### 10.1 Technical Spikes (Pre-Implementation)

| # | Spike | Question to Answer | Estimated Duration |
|---|---|---|---|
| S1 | Fast-import/export fidelity | Can `git fast-export` / `git fast-import` round-trip all object types without data loss? Test with repos containing merges, tags, binary files, empty commits. | 2 days |
| S2 | Walrus upload latency | What is the real-world latency from `PUT /v1/blobs` to blob certification (PoA) on testnet? Is it acceptable for interactive push? | 1 day |
| S3 | Walrus blob size limits | Can a 500 MB packfile be uploaded? What's the practical throughput? | 1 day |
| S4 | Sui dynamic field query performance | Can we efficiently list all dynamic fields of a Repository object to enumerate refs? What's the RPC response time with 100+ refs? | 1 day |
| S5 | Rust packfile generation | Evaluate `gix` (gitoxide) crate for programmatic packfile creation/parsing in Rust. Confirm API completeness. | 2 days |
| S6 | Remote helper stdin/stdout protocol | Build a minimal "hello world" remote helper that git can invoke. Validate the protocol handshake and data flow. | 1 day |

### 10.2 Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Walrus Rust SDK not ready | High | Medium | Use HTTP API directly via `reqwest`; wrap in an async client |
| Packfile generation complexity | Medium | High | Use `gix` crate; fallback to shelling out to `git pack-objects` |
| Walrus blob certification too slow | Low | High | Async upload with polling; user feedback during wait |
| Sui gas costs too high for large repos | Medium | Medium | Batch operations; minimize on-chain state |
| Git remote helper protocol edge cases | Medium | Medium | Start with import/export (simpler); extensive testing |
| Manifest grows too large for big repos | Low (MVP) | Low (MVP) | Post-MVP: switch to on-chain index or chunked manifests |

### 10.3 Open Questions

1. **Hash algorithm**: Should Gitrus require SHA-256 repositories (git's newer hash), or support both SHA-1 and SHA-256? SHA-256 is more aligned with modern cryptographic standards. MVP can start with SHA-1 (default git) and migrate later.
2. **Pack compaction**: When should multiple small packs be merged into a single large pack? Post-MVP concern, but architecture should not prevent it.
3. **Epoch management**: How long should Walrus blobs be stored? Permanent blobs are simplest but most expensive. Auto-renewal via Move is possible but adds complexity.
4. **Repository discovery**: How do users find repositories? MVP uses raw Sui object IDs. Post-MVP could use SuiNS names or an on-chain registry with search.
5. **Concurrency**: What happens if two pushes to the same ref race? The compare-and-swap on Sui handles this (one wins, one fails), but the failed push may have already uploaded blobs to Walrus. Those blobs become "orphaned" — acceptable for MVP.

---

## 11. Incremental Delivery Plan

### Phase 1: Foundation (Weeks 1-2)

**Goal**: Establish project structure, validate technical spikes, deploy Move contracts.

| Task | Description | Deliverable |
|---|---|---|
| 1.1 | Project scaffolding: Rust workspace with `gitrus-cli`, `gitrus-remote`, `gitrus-core` crates | `Cargo.toml` workspace |
| 1.2 | Move contract development: `repository.move`, `refs.move`, `packs.move` | Deployable Move package |
| 1.3 | Spike S6: Minimal remote helper POC | Working `git-remote-walrus` that responds to `capabilities` |
| 1.4 | Spike S1: Fast-import/export round-trip testing | Test report |
| 1.5 | Spike S5: Evaluate `gix` for packfile ops | Decision doc |
| 1.6 | Deploy Move contracts to Sui testnet | Package ID |

### Phase 2: Write Path (Weeks 3-4)

**Goal**: Enable `git push` to store objects on Walrus and update refs on Sui.

| Task | Description | Deliverable |
|---|---|---|
| 2.1 | Implement `export` command in remote helper | Parse fast-export stream |
| 2.2 | Packfile generation from fast-export objects | `.pack` + `.idx` creation |
| 2.3 | Walrus HTTP client: blob upload with certification wait | Async upload module |
| 2.4 | Sui transaction client: ref update + pack registration PTB | Sui integration module |
| 2.5 | Manifest generation and upload | Binary manifest creation |
| 2.6 | End-to-end: `git push walrus://... main` works | Integration test |

### Phase 3: Read Path (Weeks 5-6)

**Goal**: Enable `git clone` and `git fetch` from Walrus-backed repositories.

| Task | Description | Deliverable |
|---|---|---|
| 3.1 | Implement `list` command: read refs from Sui | Ref enumeration |
| 3.2 | Implement `import` command: download packs from Walrus | Pack download + unpacking |
| 3.3 | Fast-import stream generation from downloaded objects | Stream generation |
| 3.4 | End-to-end: `git clone walrus://... my-repo` works | Integration test |
| 3.5 | Incremental fetch: download only new packs | Fetch optimization |

### Phase 4: CLI & Polish (Week 7)

**Goal**: Repository management CLI, error handling, user experience.

| Task | Description | Deliverable |
|---|---|---|
| 4.1 | `gitrus init` command | Repository creation |
| 4.2 | `gitrus list`, `gitrus info` commands | Repository discovery |
| 4.3 | `gitrus config` command | Configuration management |
| 4.4 | Error handling and user-facing messages | Polished error output |
| 4.5 | Installation instructions and setup guide | README.md |

### Phase 5: Testing & Hardening (Week 8)

**Goal**: Comprehensive testing, edge case handling, documentation.

| Task | Description | Deliverable |
|---|---|---|
| 5.1 | Unit test suite | Tests for all core modules |
| 5.2 | Integration test suite | Multi-repo, multi-push scenarios |
| 5.3 | Edge case testing | Empty repos, binary files, large files, merge commits |
| 5.4 | Performance benchmarking | Latency and throughput numbers |
| 5.5 | User documentation | Complete usage guide |

---

## 12. Testing Strategy

### 12.1 Unit Tests

| Module | Test Focus |
|---|---|
| `gitrus-core::packfile` | Packfile creation/parsing, index generation, correct object serialization |
| `gitrus-core::manifest` | Manifest creation, binary format correctness, fanout table generation |
| `gitrus-core::fast_import` | Fast-import stream parsing, object extraction |
| `gitrus-core::fast_export` | Fast-export stream generation from packed objects |
| `gitrus-remote::protocol` | Remote helper protocol command parsing and response formatting |
| Move contracts | Unit tests via `sui move test`: repository creation, ref CRUD, access control |

### 12.2 Integration Tests

| Test | Description |
|---|---|
| Push-then-clone | Push a repo, clone it elsewhere, verify identical content |
| Incremental push | Push, commit more, push again, verify both packs registered |
| Incremental fetch | Clone, push new commits, fetch, verify new commits available |
| Branch operations | Create/delete branches via push, verify ref state on Sui |
| Tag operations | Push annotated and lightweight tags, verify round-trip |
| Concurrent push | Two pushes to same ref simultaneously; verify one succeeds with CAS failure for other |
| Large binary files | Push a repo with a 100 MB binary file, verify clone integrity |
| Merge commits | Push a repo with merge history, verify parent links preserved |

### 12.3 End-to-End Tests

| Test | Description |
|---|---|
| Full workflow | `gitrus init` → `git init` → commit → `git remote add` → `git push` → `git clone` (new dir) → verify |
| Interop with GitHub | Clone from GitHub, add Walrus remote, push to Walrus, clone from Walrus, verify identical |
| Multi-branch | Create 5 branches, push all, clone, verify all branches present |
| History integrity | Push repo with 1000 commits, clone, `git log --oneline | wc -l` == 1000 |

### 12.4 Git Compatibility Validation

A test suite that exercises standard git operations against a Walrus remote and compares results with a filesystem remote:

```bash
# For each test case:
# 1. Create identical repos
# 2. Push to filesystem remote AND Walrus remote
# 3. Clone from both
# 4. diff -r clone-from-fs clone-from-walrus  → must be empty
# 5. git log/show/diff in both → must be identical
```

Test matrix:
- ASCII filenames, unicode filenames, filenames with spaces
- Empty files, binary files, symlinks
- Fast-forward merges, octopus merges
- Signed commits, annotated tags
- `.gitignore`, `.gitattributes` preservation
- Submodule references (stored but not recursively resolved)

### 12.5 Walrus Persistence Validation

- Upload a packfile, wait for PoA, read it back, verify byte-exact match
- Upload, wait for epoch boundary, verify still available
- Upload with `deletable=true`, delete, verify inaccessible
- Upload with `permanent=true`, verify survives across epochs

---

## 13. Operational Considerations

### 13.1 Observability

**MVP**: Structured logging to stderr from the remote helper.

```
[2026-03-12T10:00:00Z INFO  gitrus_remote] Pushing to walrus://0xABC...
[2026-03-12T10:00:01Z INFO  gitrus_remote] Parsed 47 objects from fast-export stream
[2026-03-12T10:00:02Z INFO  gitrus_remote] Created packfile: 1.2 MB, 47 objects
[2026-03-12T10:00:05Z INFO  gitrus_remote] Uploaded pack to Walrus: blob_id=Ax7k...
[2026-03-12T10:00:08Z INFO  gitrus_remote] Walrus blob certified (PoA confirmed)
[2026-03-12T10:00:09Z INFO  gitrus_remote] Updated refs on Sui: tx=0xDEF...
[2026-03-12T10:00:09Z INFO  gitrus_remote] Push complete: 1 ref updated
```

**Metrics to track** (post-MVP):
- Push latency breakdown (pack creation, upload, certification, ref update)
- Blob sizes uploaded/downloaded
- Walrus certification wait times
- Sui gas consumption per operation

### 13.2 Failure Modes

| Failure | Impact | Recovery |
|---|---|---|
| Walrus upload fails | Push fails | Retry; blobs are idempotent (same content = same blob ID) |
| Walrus certification timeout | Push hangs | Timeout after 60s; user retries; uploaded blobs are safe |
| Sui transaction fails (gas) | Refs not updated | Blobs already on Walrus (orphaned but harmless); retry with gas |
| Sui CAS failure (concurrent push) | Push rejected | User pulls, rebases, pushes again (standard git flow) |
| Walrus read fails (aggregator down) | Clone/fetch fails | Retry with different aggregator; blobs are replicated |
| Corrupted packfile on Walrus | Clone gets bad data | Git's SHA verification catches it; re-upload needed (manual) |
| Manifest desync from actual packs | Some objects unfindable | Re-generate manifest from on-chain pack list (repair tool) |

### 13.3 Migration / Seeding

**Importing existing repositories**:
```bash
# Clone from any git remote
git clone https://github.com/user/repo.git
cd repo

# Create Walrus repository
gitrus init repo

# Push to Walrus
git remote add walrus walrus://0x<repo-id>
git push walrus --all        # all branches
git push walrus --tags       # all tags
```

No special migration tooling needed — standard git push works.

### 13.4 Deployment

**What gets deployed**:

| Artifact | Where | How |
|---|---|---|
| `git-remote-walrus` | User's `$PATH` | `cargo install gitrus-remote` or binary release |
| `gitrus` CLI | User's `$PATH` | `cargo install gitrus-cli` or binary release |
| Move package | Sui testnet → mainnet | `sui client publish` |

**No server-side infrastructure**. The entire system is client-side binary + on-chain contracts + Walrus network. This is a key architectural advantage — zero operational burden for the maintainers beyond publishing the Move package.

**Dependencies at runtime**:
- Sui wallet configured (`~/.sui/sui_config/`)
- Walrus publisher URL (configurable, defaults to public publisher)
- Walrus aggregator URL (configurable, defaults to public aggregator)
- SUI tokens for gas
- WAL tokens for storage (or publisher with existing storage resources)

---

## 14. Project Structure

```
gitrus/
├── Cargo.toml                    # Workspace root
├── crates/
│   ├── gitrus-core/              # Shared library
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── packfile.rs       # Packfile creation/parsing
│   │       ├── manifest.rs       # Manifest format
│   │       ├── fast_import.rs    # Fast-import stream parsing
│   │       ├── fast_export.rs    # Fast-export stream generation
│   │       ├── walrus.rs         # Walrus HTTP client
│   │       ├── sui.rs            # Sui RPC client (ref reads, PTB construction)
│   │       └── config.rs         # Configuration management
│   ├── gitrus-remote/            # git-remote-walrus binary
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── main.rs           # Entry point, protocol dispatch
│   │       ├── capabilities.rs
│   │       ├── list.rs           # List refs from Sui
│   │       ├── import.rs         # Download objects, emit fast-import
│   │       └── export.rs         # Read fast-export, upload to Walrus
│   └── gitrus-cli/               # gitrus management CLI
│       ├── Cargo.toml
│       └── src/
│           ├── main.rs
│           ├── init.rs           # Repository creation
│           ├── list.rs           # List repositories
│           └── info.rs           # Repository info
├── move/
│   └── gitrus/
│       ├── Move.toml
│       └── sources/
│           ├── repository.move
│           ├── refs.move
│           └── packs.move
├── tests/
│   ├── integration/
│   │   ├── push_clone_test.rs
│   │   ├── incremental_test.rs
│   │   └── branch_tag_test.rs
│   └── e2e/
│       └── full_workflow.sh
└── git/                          # Git source (reference, not built)
    └── ...
```

**Key Rust dependencies**:

```toml
[workspace.dependencies]
gix = { version = "0.72" }              # Git object/packfile handling
reqwest = { version = "0.12", features = ["json", "stream"] }  # HTTP client for Walrus
sui-sdk = { version = "1.0" }           # Sui RPC client
sui-types = { version = "1.0" }         # Sui type definitions
tokio = { version = "1", features = ["full"] }  # Async runtime
clap = { version = "4", features = ["derive"] }  # CLI argument parsing
tracing = "0.1"                          # Structured logging
serde = { version = "1", features = ["derive"] }  # Serialization
serde_json = "1"                         # JSON for config
anyhow = "1"                             # Error handling
```

---

## 15. Concrete Implementation Tickets

### Workstream A: Move Contracts

| Ticket | Title | Dependencies | Estimate |
|---|---|---|---|
| A1 | Implement `repository.move` with create/delete | None | 1 day |
| A2 | Implement `refs.move` with CRUD + CAS | A1 | 1 day |
| A3 | Implement `packs.move` with pack/manifest registration | A1 | 1 day |
| A4 | Move unit tests | A1-A3 | 1 day |
| A5 | Deploy to testnet | A4 | 0.5 day |

### Workstream B: Core Library

| Ticket | Title | Dependencies | Estimate |
|---|---|---|---|
| B1 | Walrus HTTP client (upload, download, certification check) | None | 2 days |
| B2 | Sui RPC client (read/write refs, read/write packs, PTB construction) | None | 2 days |
| B3 | Fast-export stream parser | None | 2 days |
| B4 | Packfile + index creation from parsed objects (using `gix`) | B3 | 2 days |
| B5 | Packfile + index reader / object extraction (using `gix`) | None | 2 days |
| B6 | Fast-import stream generator from extracted objects | B5 | 1 day |
| B7 | Manifest creation, serialization, deserialization | None | 1 day |
| B8 | Configuration management (Walrus URLs, Sui wallet path) | None | 1 day |

### Workstream C: Remote Helper

| Ticket | Title | Dependencies | Estimate |
|---|---|---|---|
| C1 | Remote helper binary scaffold + `capabilities` command | None | 0.5 day |
| C2 | `list` command: read refs from Sui | B2 | 1 day |
| C3 | `export` command: full push pipeline | B1, B2, B3, B4, B7 | 3 days |
| C4 | `import` command: full clone/fetch pipeline | B1, B2, B5, B6 | 2 days |
| C5 | Incremental fetch (skip already-fetched packs) | C4 | 1 day |
| C6 | Error handling, progress reporting, logging | C3, C4 | 1 day |

### Workstream D: CLI

| Ticket | Title | Dependencies | Estimate |
|---|---|---|---|
| D1 | `gitrus init` | B2, A5 | 1 day |
| D2 | `gitrus list`, `gitrus info` | B2 | 1 day |
| D3 | `gitrus config` | B8 | 0.5 day |

### Workstream E: Testing & Documentation

| Ticket | Title | Dependencies | Estimate |
|---|---|---|---|
| E1 | Unit tests for all core modules | B1-B8 | 2 days |
| E2 | Integration tests: push-clone round-trip | C3, C4 | 2 days |
| E3 | Integration tests: incremental fetch, branches, tags | C5 | 1 day |
| E4 | E2E test script | D1, C3, C4 | 1 day |
| E5 | Git compatibility test matrix | C3, C4 | 2 days |
| E6 | README, installation guide, usage examples | D1-D3 | 1 day |

### Dependency Graph

```
A1 ──▶ A2 ──▶ A4 ──▶ A5
  └──▶ A3 ──┘

B1 ─────────────────────────────────────┐
B2 ─────────────────────────────────────┤
B3 ──▶ B4 ─────────────────────────────┤
B5 ──▶ B6 ─────────────────────────────┤
B7 ─────────────────────────────────────┤
B8 ─────────────────────────────────────┘
                                        │
        C1 (parallel) ──────────────────┤
                                        ▼
                    C2, C3, C4 ──▶ C5 ──▶ C6
                                        │
                    D1, D2, D3 ─────────┤
                                        ▼
                    E1, E2, E3, E4, E5, E6
```

**Critical path**: B3 → B4 → C3 → E2 (push pipeline is the longest chain)

**Parallelizable**:
- Workstream A (Move) can proceed independently of B/C/D
- B1, B2, B5, B7, B8 can all proceed in parallel
- D1-D3 can proceed once A5 and B2 are done

**Total estimated effort**: ~8-10 engineering weeks for a single developer, or ~4-5 weeks with two developers working on parallel workstreams.

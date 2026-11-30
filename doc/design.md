# Pnix design (v0)

PerformantNix (pnix) is Nix focused on speed: Determinate's nix-src with pnix's patches and tools. PnixOS, a minimal
distribution built on pnix, lives in the same repository under `pnixos/`.

## Goals and non-goals

The goal is speed: pnix should be absurdly fast. The way there is sanity and
correctness, not tricks. A design that is correct does only the work a result
needs, and its parts agree with each other. A shortcut that has to be kept in
step with another part, a limit that fights a feature, or a second code path
that must give the same answer as the first creates work and conflict inside
pnix, and is a design flaw even when it is fast today.

Goals:

- **Fast.** Absurdly fast evaluation, rebuilds, substitution and store
  operations.
- **Correct.** The same results as Nix (below), while keeping cache.nixos.org
  usable and existing flakes and tooling working unchanged.
- **Resourceful.** Memory and disk are used for what is needed, not kept
  because nothing removes them. Disk bloat is one of the things that makes
  Nix and NixOS hard to live with:
  - every revision of a flake's source is copied whole into the store;
  - every evaluation writes all of its `.drv` files;
  - old generations, and the build-time dependencies they keep, stay until
    someone collects garbage;
  - flake inputs that do not follow each other each bring their own nixpkgs;
  - identical files are stored twice unless `auto-optimise-store` is on.

  On a server after a few weeks, the store held 419 copied source trees, 4.9
  GiB in all. pnix treats this as a defect, as it treats slowness.

Non-goals for now: changing the Nix language, changing nixpkgs package
recipes, forking nixpkgs.

## Decisions

| Decision | Choice | Reason |
|---|---|---|
| Nix base | DeterminateSystems/nix-src as a flake input, with pnix's changes as patches (changed from a full fork of upstream NixOS/nix on 2026-11-27) | Its parallel evaluator and evaluator work evaluate our NixOS desktops about 2x faster than upstream with identical `.drv` files, and porting that into an upstream base would mean re-doing ~6,000 lines of evaluator changes as they evolve |
| Inputs | upstream sources, never FlakeHub | nixpkgs from channels.nixos.org, flake-parts and git-hooks from GitHub, pinned like upstream's lock |
| Crash reporting | Sentry disabled at build time | Nothing in pnix reports anywhere; OpenTelemetry stays opt-in (needs an endpoint) |
| Language for new components | Rust | Performance-critical systems code linked into a C++ codebase: cheap FFI, no GC pauses, mature crates (HTTP/2, zstd/xz, SQLite, gitoxide) |
| Store database | SQLite, upstream schema | Required by the compatibility contract below |
| Binary cache | keep cache.nixos.org | Rebuilding nixpkgs from source is not viable |
| Flake framework for pnix and PnixOS outputs | none: plain attrsets, no core-flake | Lean and fast to evaluate; nothing evaluated that isn't needed |

## Compatibility contract

These stay identical to upstream. Everything else may change.

1. The same `.drv` for any expression, so output paths are the same and
   cache.nixos.org keeps hitting.
2. The same language semantics, including laziness. Error messages may differ.
3. The same on-disk store: `/nix/store`, NAR, narinfo, signatures and the
   SQLite schema. Upstream Nix can operate on a pnix store, so uninstalling
   pnix is always safe.
4. The upstream daemon protocol, so `nixos-rebuild`, nix-direnv,
   nix-output-monitor and similar tools keep working.
5. The `flake.lock` format.

## Architecture

```
pnix CLI  (also installed as nix, nix-build, nix-store, …)
  │
  ├── Evaluator ─── trace cache, parse cache
  │      └── intrinsics: native versions of hot nixpkgs lib functions
  │
  └── store client ──(upstream protocol | pnix protocol)──► pnixd
                                                     ├── store DB
                                                     ├── substituter
                                                     ├── builder (sandbox + native fast path)
                                                     └── garbage collector
```

## Components

### 1. Trace-based eval cache

During evaluation, record every external input read: file contents (by hash),
directory listings, path existence checks, environment variables, locked
inputs, system and settings. Store the result (a drvPath or a value) keyed by
the requested installable plus that trace. On the next run, re-verify the
trace (file metadata first, re-hash only on change). A match returns the
result without evaluating. Results that touch impure builtins such as
`currentTime` are never cached.

This makes a no-op `nixos-rebuild`, re-entering `nix develop` and `nix build`
on unchanged code near-instant, and works with the existing evaluator.

### 2. Evaluator

Suspected costs, to be confirmed by profiling: parsing thousands of files per
run, the NixOS module system merging thousands of options, the nixpkgs fixed
point with overlays, conservative Boehm GC scanning, copying flake sources into
the store, single-threaded evaluation.

- Parse cache: per-file compiled form, keyed by content hash, kept on disk.
- Lazy trees: sources stay virtual until a store path is actually needed, and
  are then copied to the same path upstream would compute.
- Intrinsics by fingerprint: a registry of hot nixpkgs `lib` functions
  (module-system internals, `mergeDefinitions`, `types.*.check`,
  `fix`/`extends`, attrset helpers), each identified by a hash of its
  normalized AST. When a loaded lambda matches, the evaluator runs a native
  implementation with identical semantics (same laziness, same errors). No
  nixpkgs fork: if nixpkgs changes a function, the fingerprint misses and the
  Nix code runs. A nightly job reports fingerprints that stopped matching on
  nixpkgs-unstable.
- Runtime: compact values, precise GC, parallel forcing of independent thunks
  for wide workloads (flake check, search, release evaluation).
- Approach: optimise the C++ evaluator first. A new Rust evaluator replaces it
  only once it produces identical `.drv` files across all of nixpkgs.

### 3. pnixd (daemon and store)

- Concurrent clients, per-path locks instead of a global lock.
- SQLite with the upstream schema; one transaction per closure; one durability
  sync per batch rather than per path. Pnix-only data (traces, cache metadata)
  lives in a separate database.
- Speaks the upstream worker protocol plus a pnix protocol with batched
  queries and streamed progress.
- Garbage collection runs concurrently with builds.

### 4. Substituter

Closure query, then many narinfo requests in flight over HTTP/2 with a
persistent narinfo cache, then parallel NAR downloads largest-first, then
decompress, unpack and hash straight into the store with no temporary files,
then one batched registration.

cache.nixos.org's compression is fixed; parallelism across paths is not.
Pnix's own cache would use zstd and content-defined chunking; reuse Attic
rather than writing one.

### 5. Builder

- Trivial-builder fast path: a registry of the exact derivation shapes produced
  by nixpkgs' trivial builders (`writeText`, `writeTextFile`, the standard
  `runCommand` forms, `symlinkJoin`, `linkFarm`, …). Matching derivations run
  natively in the daemon with no bash and no sandbox. Output must be
  NAR-identical to a normal build, verified in CI by building every matched
  derivation both ways. A NixOS rebuild is mostly these.
- Sandbox: measure per-build setup cost (namespaces, per-input bind mounts)
  before choosing between reusable sandbox templates and cheaper input
  exposure.

### 6. Fetchers and flakes

Read git repositories from the object database without a checkout, fetch
inputs in parallel, cache tarballs by hash, keep the lock format.

## Testing

| Test | Checks | When |
|---|---|---|
| `.drv` identity | nixpkgs release set, NixOS configurations and NixOS tests evaluated by upstream Nix and pnix; every drvPath matches | A slice per PR; full set nightly against nixpkgs-unstable |
| Language | upstream language test suite plus differential fuzzing of values and errors | Every PR |
| Intrinsics | each native implementation against its Nix original on generated inputs, including strictness | Every PR |
| Store compatibility | upstream Nix on a pnix store, and the reverse | Every PR |
| Fast-path builds | NAR equality with a normal build | Nightly |
| Benchmarks | B1–B7; a regression fails the PR | Every PR |

Benchmarks:

- B1: NixOS system evaluation, cold and warm
- B2: no-op `nixos-rebuild switch`
- B3: `nix develop` startup
- B4: `nix search`
- B5: substituting a ~2 GB closure
- B6: flake lock with many inputs
- B7: full nixpkgs evaluation, throughput and memory

Targets are set after the baseline. Stretch goals: B2 under 1 s, warm B1
under 100 ms.

## Phases

0. Fork, comparison harness, benchmarks, profiling baseline.
1. Trace cache, batched substitution and registration, lazy trees, trivial
   builder fast path, in the C++ codebase.
2. pnixd replaces the daemon.
3. New evaluator and intrinsics.
4. Optional bash-free stdenv for pnix's own packages, with its own cache.

## Repository layout

pnix does not carry a copy of Nix. Determinate's nix-src is a pinned flake
input; pnix's changes to it are patch files applied to its components.

```
flake.nix               inputs: nixpkgs (channels.nixos.org), nix-src (GitHub)
nix/nix.nix             nix-src's components with pnix's patches and switches
nix/patches/            pnix's changes to Nix's C++
nix/tools.nix           pnix-evald, pnix-harness, apps, checks, dev shell
nix/outputs.nix         every flake output, as plain attrsets
src/pnix-evald/        Rust: the resident evaluator
src/pnix-harness/      Rust: the .drv oracle and benchmarks
pnixos/                PnixOS modules and example systems
doc/                    design, measurements, research
```

nix-src builds with the nixpkgs revision Determinate tests it against, fetched
from GitHub instead of FlakeHub. PnixOS and the harness use their own pinned
nixpkgs. Updating Nix means bumping `nix-src` in `flake.lock`; a patch that no
longer applies fails the build. To work on a patch, check out nix-src at the
locked revision, apply `nix/patches/`, edit, and export the diff.

## Phase 0 tooling

`pnix-harness` (`src/pnix-harness/`) is documented in
[harness.md](harness.md).

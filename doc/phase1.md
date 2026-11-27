# Phase 1: the cheap 80%

Measured on an aarch64-darwin laptop (10 cores, 16 GiB) against an upstream
2.34 daemon, with nixpkgs pinned to this repository's `flake.lock`. The
fixture is a Hyprland and Claude Code desktop NixOS system. "Upstream" is
this fork's base before the changes.

None of the changes touches the evaluator, the derivation format or the
daemon protocol. Every `.drv` is identical, and a penix client works
against an upstream daemon.

## Shipped

> **Superseded on the Determinate base.** penix moved onto
> DeterminateSystems/nix-src. Its asynchronous path writer already batches
> derivation and `toFile` writes off the evaluation thread (store overhead
> about 0.16 s on the desktop, against 0.35 s with the changes below), so the
> instantiation changes below were dropped there. The `path:` fingerprint
> fix is kept.

### Instantiation round trips (`libstore`, `libexpr`)

Evaluating the desktop system to its `.drv` cost about 15,800 synchronous
daemon requests: a temp root and a validity check per derivation, and a
full re-send of every `builtins.toFile` result.

- `AddTempRoot` is pipelined. The request is flushed immediately and its
  acknowledgement is read just before the reply to the next request on the
  same connection (`deferredReplies`). The daemon handles requests in order,
  so the root is registered before anything later is answered. At most 32
  replies are outstanding, which stays inside an 8 KiB socket buffer.
- `Store::ensureTextObject()` is the one path for derivations and
  `builtins.toFile`. When the object already exists in the real store
  directory, the daemon client records it instead of asking. Everything
  recorded is checked with one `QueryValidPaths`: before any other daemon
  request (`getConnection()`), merged into the next single validity check,
  every 1024 objects, and when the store is destroyed. Anything invalid is
  added then, in recording order, which is dependency order.
- `builtins.toFile` and sources that miss the fetcher cache compute their
  store path locally and send contents only if the path is missing.

Result: 15,800 requests to about 830. In direct runs the desktop eval went
from 4.6 s to 3.6 s; the `nixos-eval` benchmark median went from 4.13 s to
3.71 s. Pure evaluation is about 3.2 s, so most of the remaining time is the
evaluator itself.

### Locked `path:` inputs (`libfetchers`)

The path input scheme had no fingerprint, so mounting a locked `path:` input
re-hashed the whole tree on every evaluation. It now uses the NAR hash, as
tarballs do, and shares the fetcher cache entry with `getAccessor()`. One
attribute of a flake with a nixpkgs-sized `path:` input went from 5.3 s to
0.07 s (`flake-copy` benchmark median). `path:` flakes also get an eval cache fingerprint as a result.

The oracle's quick run (2 chunks per release system, 25,889 packages, and
6 NixOS systems) finds every `.drv` identical. Upstream's unit tests and
the store, GC, daemon and flake functional tests pass.

## Investigated and dropped

- **Parallel NAR prefetch.** Downloads wait for their references, and for
  65% of a python3 closure copy only one download was in flight. A
  prefetcher that starts every download at once worked as designed (23
  concurrent, 1.8 s single-stream instead of 10.8 s) and gained nothing:
  one stream of a large NAR already reaches the link's ~20 MB/s. The earlier
  per-connection estimate came from a 3 MB file, where latency dominates.
  Worth retrying only on a link that one stream cannot fill.
- **Re-downloading locked inputs.** Inputs from `flake.lock` are final and
  already reuse a store path with the locked NAR hash, even from an empty
  cache. Only an input that carries a `narHash` but has no lock entry is
  downloaded again, and reusing the store path there would lose
  `lastModified`, which reaches `.drv` contents.
- **No-op eval cache for flakes.** Already there: unchanged flakes,
  including dirty git trees (fingerprinted by head revision plus a hash of
  the dirty files), re-evaluate in 0.06 to 0.08 s.

## Still open

- **Non-flake evaluation** (`nix-build`, `nix-shell`, classic
  `nixos-rebuild`) has no eval cache and takes the full 3.7 s every time.
  It needs the trace-based cache from the design: record every file,
  directory, environment variable and setting the evaluation observes, and
  re-validate them on the next run.
- **Evaluation after an edit** is a full re-evaluation. Making it
  incremental is the larger project and the bigger daily win.
- **The evaluator itself** (3.2 s for the desktop system, about 15% of it
  garbage collection).

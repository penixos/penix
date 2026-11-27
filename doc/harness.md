# penix-harness

Two checks that every penix change has to pass, run with a reference Nix
(default: nixpkgs' `nixVersions.latest`) and a candidate Nix (default: this
repository's `nix-cli`) side by side.

```
nix run .#oracle            compare every .drv
nix run .#bench             time the benchmark suite
nix run .#bench -- --list   list the benchmarks
```

Both accept `--nixpkgs`, `--reference`, `--candidate` (a Nix `bin`
directory) and `--out` (default `penix-harness-out/`). `--help` lists the
rest.

## oracle

The compatibility contract says penix must produce the same `.drv` as
upstream for every expression. The oracle checks that on the largest
expression there is: nixpkgs.

- It drives nixpkgs' own CI walker (`ci/eval/pre-eval.nix` and
  `ci/eval/chunk.nix`, also used by Lix's CI), so the attribute set is the one
  nixpkgs CI keeps evaluable.
- Each implementation evaluates every chunk against `dummy://`, which computes
  `.drv` and output paths without writing to any store.
- For every attribute it compares `drvPath` and all output paths. It also
  compares the pre-evaluation result itself and the toplevel `.drv` of three
  NixOS systems: minimal, a Hyprland desktop with Claude Code, and the minimal
  installer ISO.
- Systems default to nixpkgs' release systems (`x86_64-linux`,
  `aarch64-linux`, `aarch64-darwin`). By default it evaluates the first two
  chunks of each (a few minutes); `--full` evaluates all of them (about 35
  minutes on a 10-core laptop). `--jobs` defaults to one evaluation per 6 GiB
  of RAM.

The report goes to `oracle-report.json`, with mismatches, attributes present
on one side only, evaluation failures, and CPU time and peak memory per
implementation. The exit status is 0 only if everything compared is identical
and nothing failed.

## bench

`nix run .#bench` is the quick suite (about three minutes on a laptop);
`--full` adds runs, larger inputs and the slow `nix search` benchmarks;
`--offline` skips the download benchmark; `--only a,b` picks benchmarks.

Each benchmark alternates reference and candidate run by run, so drift on the
machine affects both. Every command runs with an isolated user config
(`flake-registry` empty, so nothing fetches the global registry) and its own
`XDG_CACHE_HOME`: one warm cache per implementation, or a fresh one where a
benchmark is cold. Wall time, CPU time and peak RSS come from `wait4`.

The NixOS and dev-shell fixture takes nixpkgs as the same locked tarball
input as this repository's `flake.lock`, so it measures what a real flake
pays. Only `flake-copy` uses a `path:` input, on purpose.

| Benchmark | Measures |
|---|---|
| `nixos-eval` | `nix path-info --derivation` of a Hyprland desktop system, eval cache off |
| `nixos-eval-cached` | the same with a warm eval cache |
| `nixos-noop-build` | `nix build` of the already-built system (Linux only) |
| `develop` | `nix develop --command true` on a primed shell |
| `flake-lock` | locking 32 local `git+file` inputs from an empty cache |
| `flake-copy` | one attribute of a flake whose input is a local nixpkgs-sized `path:` |
| `nixpkgs-eval` | nixpkgs CI attributes to `.drv` paths (1000; 5000 with `--full`) |
| `substitute` | `nix copy` of a closure (`--substitute`, default `python3`) from cache.nixos.org into an empty store |
| `search`, `search-cached` | `nix search` over nixpkgs, eval cache off and warm (`--full` only) |

The fixtures (a flake over the pinned nixpkgs, local git inputs) are
generated at run time under the output directory and never committed.
Results go to `bench.json`, and a table prints to stdout.

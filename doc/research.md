# What to cut: research and measurements

Goal: a config edit followed by a switch should take a couple of seconds, not
ten or more. This combines local measurements with prior art.

- **Local measurements** were taken on an aarch64-darwin laptop (10 cores,
  16 GiB) against the Hyprland plus Claude Code desktop fixture, with
  nixpkgs pinned to `flake.lock`.
- **Prior art** comes with sources.
- **Unmeasured items:** anything about building and activating on Linux is
  from prior art, because those steps cannot run on this machine.

## Where the time goes today

| Step of "edit, then switch" | Cost | Source |
|---|---|---|
| Evaluation of the desktop system | 3.3 s | measured |
| … of which nixpkgs package derivations | 59% | measured (`eval-profiler`) |
| … NixOS modules | 27% | measured |
| … everything else | 14% | measured |
| Local builds after a small edit | 4–12 derivations | prior art (dry runs) |
| … per tiny build (`writeText`, `runCommand`) | 160–330 ms here; 20–60 ms sandbox plus ~16 ms stdenv on Linux | measured; nixidae#1599, discourse 24298 |
| … `system-units` (bash, thousands of `ln`) | 2.8 s, vs 79 ms in a compiled rewrite | nixpkgs#479442 |
| Activation | 5–7 s in one report | discourse 46462 |
| No-op re-evaluation (flake eval cache, dirty trees too) | 0.06 s | measured |

### Why evaluation is expensive

A derivation's hash covers its whole build-time graph. So evaluating one
desktop instantiates about 7,800 derivations (5,526 unique): the stdenv
bootstrap, GCC, LLVM, Rust, Go, about 430 Python and 130 Perl derivations,
and about 2,400 source fetches. They are identical for everyone on the same
nixpkgs revision, and Hydra has already built every one of them.

Things that pull in whole toolchains:

- **GHC and about 350 Haskell derivations**, via ShellCheck in
  `pre-switch-checks`
- **rustc and LLVM**, via `switch-to-configuration-ng`
- **Go**, via `libcap`
- **pandoc**, via `iptables`

## What does not help (measured)

- **Garbage-collector tuning.** A bigger initial heap, or disabling GC,
  gives the same or worse.
- **Most single NixOS toggles.** Installer tools, `command-not-found`,
  `defaultPackages`, firewall and containers each make ±3%, which is within
  noise.
- **Trimming the module list.** It is unsound (see cut 4) and was dropped.
- **Parallel NAR prefetch on a ~20 MB/s link.** One stream already fills
  the link (see phase1.md).
- **A Rust evaluator rewrite.** Snix measures 2.5–11× *slower* than CppNix
  today.

## The cuts, ranked by payoff for effort

### 1. Package-graph cache (Nix fork) — evaluation 3.3 s → about 0.6–1 s

Persist, per nixpkgs package attribute, its `drvPath`, output paths and the
derivation hash its dependents need. Key it on the nixpkgs NAR hash, the
system, and a data-only nixpkgs config. On a hit:

- `drvPath` and `outPath` come from the cache, with exact string context via
  `appendContext`;
- the package's subtree is never evaluated;
- other attributes stay lazy.

The `.drv` files stay byte-identical, which the oracle checks. If a cached
`.drv` is missing from the store (garbage-collected), it falls back to
normal evaluation.

- **Ceiling, measured:** evaluating the desktop again in the same process
  with packages already evaluated costs 0.94 s instead of 3.27 s, which is
  3.5× less. With the slim defaults below it costs 0.61 s, which is 5.4× less.
- **Prior art:** none general. The flake eval cache stores only the
  requested attribute. Lix#925 mentions a user-space `drvPath` cache with no
  numbers.
- **What PenixOS must do:** instantiate one `pkgs` (`readOnlyPkgs`) with a
  config that is plain data, for example an unfree allow-list instead of a
  predicate function, so the key is sound.

### 2. Slim PenixOS defaults (distro) — −22% evaluation, many fewer local builds

Documentation, the NixOS manual, default fonts, containers and installer
tools all off: 3.27 s → 2.54 s, measured. Turning documentation off alone
gives −19%. This also removes local builds such as the NixOS manual HTML,
man-db and the installer tools. The ShellCheck-to-GHC subgraph is the next
thing to remove (not measured). The trade-off is no offline NixOS manual and
no `nixos-install` on the installed system. `nixos-install` is not needed,
because the installer is image-based.

### 3. Fast path for trivial builds (Nix fork) — about 0.2–0.3 s per tiny build to milliseconds

`writeText`, `runCommand`, `symlinkJoin` and the unit/etc generators make up
most of the 4–12 local builds after an edit and of the 284–292 on a first
build. Recognise exact derivation shapes and build them natively, with no
sandbox and no bash. Outputs must be byte-identical, which the oracle checks.
`builtin:write-file` (nix#14011) is the upstream version of this idea.
Together with the compiled unit linker (nixpkgs#479442, carried in PenixOS)
it removes about 3 s from any edit that touches a systemd unit.

### 4. Trimming the module list — dropped

Removing modules from `baseModules` is unsound. Error-driven trimming only
finds modules whose options something reads. It cannot see modules that
contribute config to options declared elsewhere: kernel parameters, `/etc`
files, udev rules, or `mkIf` blocks conditioned on other modules' options.
Leaving one out changes the system with no error. A hand-curated list has
the same flaw, and is only checked against the configs someone tested.

A demand-driven module system with a conservative index (every option path
a module could define) would be sound, but it has an uncertain payoff.
Modules that build attribute names dynamically would have to always load,
and PAM-style modules read many other modules' options. So we are not
pursuing it. NixOS keeps evaluating every module. Cut 1 removes the larger,
package share of the cost instead.

### 5. Interpreter-free activation and boot (distro) — seconds per switch and per boot

Use the `/etc` overlay with the Rust composefs dump (nixpkgs#529425),
userborn instead of the Perl users script, `nixos-init`, and `--no-reexec`.
For boot: no `NetworkManager-wait-online`, no udev-settle, keep the
`nix-gc` and `fstrim` timers off the boot path, and a bootloader timeout
of 0. This needs measuring on a Linux machine.

### 6. Parallel evaluation (Nix fork) — 2.5–4× on cold and wide evaluation

Port Determinate's evaluator (nix-src#125, LGPL): atomic thunk states and a
lock-free symbol table. Published: `nix flake show` 4.1×, `nix search` 3.0×,
`nix flake check` 3.7×. It does not parallelise one NixOS system on its own,
but the package graph from cut 1 is exactly the wide part. The risks are
concurrency bugs and the missing infinite-recursion detection that blocked
it upstream. High effort, but working code exists.

### 7. Substitution on fast links (Nix fork) — up to 2.5× for deep closures

- Prefetch every narinfo in the closure breadth-first, because the CDN
  answers in 48–140 ms per request (Lix#605).
- Download and unpack before references are valid, registering in
  dependency order. Determinate measured 2.5× for `nix copy`.
- Turn on HTTP/3.

None of this helps on a bandwidth-bound link. New NARs on cache.nixos.org
are zstd at an effective level of about 6–8 rather than the configured 19,
so they are about 2× xz in size. Worth raising with NixOS/infra.

## Expected result for "edit, then switch" on the desktop

| Step | Today | After cuts 1, 2, 3 and 5 |
|---|---|---|
| Evaluation | 3.3 s | 0.4–1 s |
| Local builds | ~1–4 s | well under 1 s |
| Activation | several seconds (Linux, not measured) | about 1–2 s |
| **Total** | **~10 s or more** | **~2–3 s** |

The evaluation numbers are measured ceilings. The build and activation
numbers come from prior art and need checking on a NixOS machine before
anyone relies on them.

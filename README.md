# penix

A faster Nix, and PenixOS: a minimal NixOS that boots into Hyprland with a
terminal running Claude Code.

penix builds Determinate's Nix (`nix-src`, a flake input) with its own patches.
Its `nix` hands flake builds and raw evaluations to a resident evaluator,
`penix-evald`, which reuses unchanged flake inputs and package sets between
commands, and its store asks binary caches about everything a build needs at
once instead of one dependency level at a time. Every change is checked by an
oracle that compares `.drv` files against upstream Nix across nixpkgs, so the
binary cache stays usable.

```
nix build .#penix                penix's Nix (bin/nix through the evaluator)
nix build .#nix                  penix's Nix without the front end
nix run .#oracle                 compare .drv files against upstream Nix
nix run .#bench                  benchmark against upstream Nix
nix run .#cache-push -- DIR      sign penix's packages into a static binary cache
nix flake check                  build, test, lint and format checks
```

Any NixOS flake: `penix.lib.nixosSystem { nixpkgs; system; config; modules; }`
gives the same system as `nixpkgs.lib.nixosSystem` and lets the evaluator reuse
its package set when `config` is plain data.

`nixosModules.evaluator` keeps warm evaluators for services and CI jobs, and
`nixosModules.fast` builds systemd unit trees in one process.

PenixOS: `lib.penixos.nixosSystem { system; modules; }`, with the modules
`nixosModules.penixos` (all of the below), `penixos-slim`, `penixos-fast`,
`penixos-desktop`, `penixos-claude` and `penixos-cache`; `penixos-image` and
`penixos-installer` build an installable disk image and the ISO that writes it.
`penixos-rebuild` rebuilds a PenixOS machine from `/etc/penixos`.

[penix.dev](https://penix.dev) is `site/`: static pages over an ASCII swarm that
`site/swarm/` draws in WebAssembly (`site/build.sh` builds it), published to
GitHub Pages by `.github/workflows/pages.yml`.

Decisions and measurements: [doc/design.md](doc/design.md),
[doc/research.md](doc/research.md), [doc/phase1.md](doc/phase1.md),
[doc/phase2.md](doc/phase2.md), [doc/phase3.md](doc/phase3.md),
[doc/harness.md](doc/harness.md).

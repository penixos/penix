# Phase 2: the resident evaluator, PenixOS and its installer

Measured on an aarch64-darwin laptop unless stated otherwise.

## Evaluation

| Case | plain penix `nix` | `penix-evald` after an edit |
|---|---|---|
| PenixOS desktop (shared package set) | 3.1 s (1 core), 1.6 s (10 cores) | about 0.8 s |
| A flake over `nixpkgs.legacyPackages` | 3.3 s | about 1.0 s |
| A standard `nixpkgs.lib.nixosSystem` | 1.5 s | no gain |

`.drv` files are identical to plain `nix` in every case.

How it works:

- `builtins.penixShare KEY VALUE` (patch `penix-share-primop.patch`) evaluates
  `VALUE` once per `KEY` for the lifetime of the evaluator. The stored value is
  the caller's own thunk, so sharing needs no copying. Within one `nix`
  invocation it shares identical work, such as a package set used by several
  NixOS configurations; in `penix-evald` it lasts across evaluations.
- `share-unchanged-flake-inputs.patch` keys every flake input by its locked
  attributes and the keys of its own inputs. That key determines the input's
  outputs in pure evaluation, so an unchanged input is evaluated once. The
  root, overridden, relative and build-time inputs are never shared.
- PenixOS builds its one package set from data-only config and shares it under
  a key of the nixpkgs source, system and config. A standard `nixosSystem`
  instantiates nixpkgs inside the module system, which no input-level sharing
  can reach.

## penixos-rebuild

Evaluates through `penix-evald` (falling back to plain `nix`), builds, sets
the system profile and runs `switch-to-configuration`, printing the time of
each phase. `rollback` switches to the previous generation.

## Activation

PenixOS replaces `switch-to-configuration-ng` with a patched build that skips
reloading every logged-in user's manager when the user units did not change.
That step cost about 500 ms per user on every switch, including no-ops.

## Installer

- `penixos-image`: a GPT image built with systemd-repart. The ESP holds
  systemd-boot and a unified kernel image. The root partition holds the
  system closure, a registration file loaded into the Nix database on first
  boot, and grows to fill the disk (systemd-repart in the initrd, then
  `autoResize`).
- `penixos-installer`: a minimal ISO with the image and `penixos-install`,
  which writes the image to a disk and moves the backup GPT to its end. No
  evaluation or store copying happens at install time.
- First boot seeds `/etc/penixos`, a git repository with the flake the system
  is rebuilt from, owned by the desktop user.

## Claude Code

`/etc/claude-code/managed-settings.json` allows editing `/etc/penixos`,
`sudo penixos-rebuild` and read-only git and nix commands;
`/etc/claude-code/CLAUDE.md` explains how the system is changed, tested,
kept and rolled back. The desktop user may run `penixos-rebuild` without a
password, which makes it root-equivalent; `penixos.claude.passwordlessRebuild`
turns that off. Hyprland starts the terminal with Claude Code in the config
directory.

## Open problems

- penix's Nix is in no binary cache, so a PenixOS install or update compiles
  Nix from source. penix needs a cache.
- A 3 GB, small-disk builder cannot build the image: it needs several GB of
  scratch space for the closure.

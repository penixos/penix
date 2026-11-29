# penix

A faster Nix, and PenixOS: a minimal OS that boots straight into Hyprland.

## Try PenixOS

On x86_64 Linux with KVM (Arch/Omarchy: `sudo pacman -S qemu-desktop edk2-ovmf`):

```
curl -fsSLO https://git.borodutch.com/penixos/penix/raw/branch/main/penixos/vm.sh
sh vm.sh --fresh
```

`vm.sh` downloads the latest image (about 900 MB) from cache.penix.dev into
`~/.cache/penixos` and boots it in a window from a 16 GB virtual USB stick.
`--fresh` starts from a blank stick, so you see the first boot; without it the
stick keeps its `/home` and downloaded apps from the last run, and the image is
downloaded again only when a newer one is published. The welcome notification
says how many seconds after the kernel started the desktop was ready.

Click into the window and press Ctrl+Alt+G so SUPER shortcuts reach PenixOS
(press it again to release). SUPER + K lists the keybindings, SUPER + RETURN
opens a terminal, and SUPER + SHIFT + B starts LibreWolf, which is downloaded
the first time. If the window stays black, replace `virtio-vga-gl` with
`virtio-vga` and `gl=on` with `gl=off` at the end of `vm.sh`.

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
`penixos-desktop` and `penixos-cache`; `penixos-image` and
`penixos-installer` build an installable disk image and the ISO that writes it.
`penixos-rebuild` rebuilds a PenixOS machine from `/etc/penixos`.

[penix.dev](https://penix.dev) is `site/`: static pages over an ASCII swarm that
`site/swarm/` draws in WebAssembly (`site/build.sh` builds it), published to
GitHub Pages by `.github/workflows/pages.yml`.

Bare PenixOS (`penixos/bare/`) drops the NixOS module system and systemd: the
whole OS is one attrset ([desktop.nix](penixos/bare/desktop.nix)), booted as a
unified kernel image, a busybox-only initrd and busybox init, with the store as
a squashfs partition. On first boot it turns the rest of the stick into a
`penix-data` partition that keeps a writable layer over the store, Nix's
database and `/home`. To put it on a USB stick (UEFI, Secure Boot off):

```
nix build .#packages.x86_64-linux.image   or aarch64-linux
penixos/flash.sh                          list external disks
penixos/flash.sh result disk4             write it (macOS disk4, Linux sdb)
penixos/vm.sh [--fresh] [IMAGE]           or try it in QEMU/KVM on x86_64 Linux;
                                          without IMAGE it downloads the latest one
```

It boots into Hyprland set up like Omarchy: its keybindings (SUPER + K lists
them), a top bar and web apps (SUPER + SHIFT + Y for YouTube, A for ChatGPT,
...) that each get their own LibreWolf profile. LibreWolf isn't in the image:
the first time it starts, Nix (upstream Nix for now, not penix's) downloads it
from cache.penix.dev. Wired networks connect on their own; for Wi-Fi press
SUPER + CTRL + N. The welcome notification says how many seconds after the
kernel started the desktop was ready, and whether this was the first boot;
`dmesg | grep penix:` shows each boot stage.

Decisions and measurements: [doc/design.md](doc/design.md),
[doc/research.md](doc/research.md), [doc/phase1.md](doc/phase1.md),
[doc/phase2.md](doc/phase2.md), [doc/phase3.md](doc/phase3.md),
[doc/harness.md](doc/harness.md).

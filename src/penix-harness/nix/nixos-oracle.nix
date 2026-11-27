{ nixpkgs, system }:
let
  evalConfig =
    modules:
    (import (nixpkgs + "/nixos/lib/eval-config.nix") {
      system = null;
      modules = modules ++ [ { nixpkgs.hostPlatform = system; } ];
    }).config;
  installer = evalConfig [
    (nixpkgs + "/nixos/modules/installer/cd-dvd/installation-cd-minimal.nix")
  ];
in
{
  minimal = (evalConfig [ ./minimal.nix ]).system.build.toplevel.drvPath;
  desktop = (evalConfig [ ./desktop.nix ]).system.build.toplevel.drvPath;
  installer = installer.system.build.isoImage.drvPath;
}

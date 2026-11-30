{ lib, options, ... }:
{
  config = lib.mkIf (options.system ? systemBuilderArgs) {
    system.systemBuilderArgs.allowSubstitutes = false;
  };
}

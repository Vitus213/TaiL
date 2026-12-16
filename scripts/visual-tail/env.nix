let
  pkgs = (builtins.getFlake "git+file://${toString ../..}").inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
in pkgs.buildEnv {
  name = "tail-visual-tools";
  paths = [
    pkgs.sway-unwrapped pkgs.grim pkgs.chromium
    (pkgs.python3.withPackages (ps: [ ps.pillow ps.playwright ]))
  ];
  pathsToLink = [ "/bin" ];
}

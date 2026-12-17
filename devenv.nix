{ pkgs, ... }:

{

  languages.rust = {
    enable = true;
    components = [ "rustc" "cargo" "clippy" "rustfmt" "rust-analyzer" ];
  };
  languages.opentofu.enable = true;
  
  treefmt = {
    enable = true;
    config.programs = {
      rustfmt.enable=true;
    };
  };

  git-hooks.hooks = {
    treefmt.enable = true; # Auto-formats staged files
    clippy.enable = true;
  };
}

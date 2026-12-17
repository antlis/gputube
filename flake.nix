{
  description = "gputube: lightweight, configurable YouTube desktop client (GPUI, embedded mpv, yt-dlp)";

  # The same nixpkgs-unstable revision as nix/unstable.nix: YouTube breaks old yt-dlp quickly,
  # so yt-dlp, deno and mpv come from a recent one. (Bump both together.)
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/c59305bab2065cfecc4944690d9eedbb56f3a9fa";

  # Builds the Rust dependencies as their own derivation, so a new release of the app doesn't
  # recompile all ~730 crates (see package.nix).
  inputs.crane.url = "github:ipetkov/crane";

  outputs = { self, nixpkgs, crane }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      build = pkgs: withShaka: pkgs.callPackage ./package.nix {
        inherit withShaka;
        mpv = pkgs.mpv-unwrapped;
        craneLib = crane.mkLib pkgs;
      };
    in
    {
      packages = forAllSystems (pkgs: rec {
        gputube = build pkgs false;
        gputube-shaka = build pkgs true;
        default = gputube;
        # Old names, so existing configs keep building.
        unbloatedtube = gputube;
        unbloated-youtube = gputube;
      });

      # For a NixOS / home-manager config that has its own nixpkgs: pkgs.gputube / pkgs.gputube-shaka.
      overlays.default = final: _prev: rec {
        gputube = build final false;
        gputube-shaka = build final true;
        unbloatedtube = gputube;
        unbloated-youtube = gputube;
      };
    };
}

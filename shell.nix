{ pkgs ? import <nixpkgs> { } }:
let
  unstable = import ./nix/unstable.nix;
in
pkgs.mkShell rec {
  nativeBuildInputs = with pkgs; [ pkg-config cmake clang ];
  buildInputs = with pkgs; [
    rustc cargo
    fontconfig freetype libxkbcommon wayland vulkan-loader libglvnd
    libxcb libx11 libxcursor libxi libxrandr
    openssl zstd alsa-lib
  ];
  # mpv on FFmpeg 9 for its http `request_size` option: YouTube throttles mpv's single long
  # download to ~150 KB/s (stutter); 10 MB range requests stream at full speed.
  # The unwrapped mpv uses the yt-dlp below (the wrapped one bundles its own).
  packages = [ unstable.yt-dlp unstable.deno unstable.mpv-unwrapped ];
  # The video is played in-process with libmpv when available (Wayland and X11 inline).
  GPUTUBE_LIBMPV = "${unstable.mpv-unwrapped}/lib/libmpv.so.2";
  # Optional SponsorBlock support (Settings → Player), loaded into mpv as a script.
  GPUTUBE_SPONSORBLOCK = "${pkgs.mpvScripts.sponsorblock-minimal}/share/mpv/scripts/sponsorblock_minimal.lua";
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath buildInputs;
}

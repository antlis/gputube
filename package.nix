{ lib
, rustPlatform
, pkg-config
, cmake
, clang
, makeWrapper
, runCommand
, fontconfig
, freetype
, libxkbcommon
, wayland
, vulkan-loader
, libglvnd
, libxcb
, libx11
, libxcursor
, libxi
, libxrandr
, openssl
, zstd
, alsa-lib
, mpv
, yt-dlp
, deno
, mpvScripts
  # crane's library (the flake passes it): it builds the dependencies as a derivation of their own,
  # so a new version of this app recompiles only this crate. Without it (default.nix) everything
  # is built in one go.
, craneLib ? null
}:
let
  buildInputs = [
    fontconfig freetype libxkbcommon wayland vulkan-loader libglvnd
    libxcb libx11 libxcursor libxi libxrandr
    openssl zstd alsa-lib
  ];

  common = {
    pname = "gputube";
    version = (lib.importTOML ./Cargo.toml).package.version;

    src = lib.fileset.toSource {
      root = ./.;
      fileset = lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./src ./tools/sabr-probe/Cargo.toml ./tools/sabr-probe/src ./assets ./packaging ./vendor ];
    };

    # There are no automated tests; running them would also compile the whole test profile.
    doCheck = false;

    nativeBuildInputs = [ pkg-config cmake clang makeWrapper ];
    inherit buildInputs;
  };

  # Stub only the workspace binaries and normalize the release version for cache reuse.
  # Crane's automatic stubbing also empties the patched blade-graphics library,
  # which blade-util needs to compile. Keep both vendored libraries intact.
  depsSrc = runCommand "gputube-deps-src" { } ''
    mkdir -p $out/src $out/tools/sabr-probe/src
    echo 'fn main() {}' > $out/src/main.rs
    cp $out/src/main.rs $out/tools/sabr-probe/src/main.rs
    cp ${./tools/sabr-probe/Cargo.toml} $out/tools/sabr-probe/Cargo.toml
    cp -r ${./vendor} $out/vendor
    sed '0,/^version = ".*"/s//version = "0.0.0"/' ${./Cargo.toml} > $out/Cargo.toml
    sed '/^name = "gputube"$/{n;s/.*/version = "0.0.0"/}' ${./Cargo.lock} > $out/Cargo.lock
  '';

  # The app runs mpv and yt-dlp (which needs deno for YouTube's JavaScript challenges) as programs,
  # and gpui loads Vulkan and the window system libraries at run time. Under Wayland the app also plays
  # the video itself, through libmpv (GPUTUBE_LIBMPV) and EGL (libglvnd). SponsorBlock is a script mpv loads.
  rest = {
    postInstall = ''
      test -x $out/bin/sabr-probe
      install -Dm644 packaging/sabr-probe.LICENSE $out/share/licenses/gputube/sabr-probe.LICENSE
      install -Dm644 packaging/gputube.desktop $out/share/applications/gputube.desktop
      install -Dm644 packaging/gputube.svg $out/share/icons/hicolor/scalable/apps/gputube.svg
      wrapProgram $out/bin/gputube \
        --prefix PATH : ${lib.makeBinPath [ mpv yt-dlp deno ]} \
        --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath buildInputs} \
        --set-default GPUTUBE_LIBMPV ${mpv}/lib/libmpv.so.2 \
        --set-default GPUTUBE_SPONSORBLOCK ${mpvScripts.sponsorblock-minimal}/share/mpv/scripts/sponsorblock_minimal.lua
      # Old command names, so key bindings and scripts keep working.
      ln -s gputube $out/bin/ubt
      ln -s gputube $out/bin/unbloatedtube
      ln -s gputube $out/bin/unbloated-youtube
    '';

    meta = {
      description = "Lightweight, configurable YouTube desktop client: GPUI, embedded mpv, yt-dlp";
      homepage = "https://github.com/antlis/gputube";
      mainProgram = "gputube";
      license = lib.licenses.agpl3Only;
      platforms = lib.platforms.linux;
    };
  };
in
if craneLib == null then
  rustPlatform.buildRustPackage (common // rest // {
    cargoLock = {
      lockFile = ./Cargo.lock;
      outputHashes = {
        "innertube-0.0.0" = "sha256-EQNrgtnO2YtcyY6l4djZUoyDviv18pNYA6FdN7NqWVw=";
        "botguard-rs-0.1.0" = "sha256-HLXRrYWDVs4FuhBD1SA5eP/Em5cnnd7s5AxxcTxz65E=";
      };
    };
  })
else
  craneLib.buildPackage (common // rest // {
    # Compiled from depsSrc (see above), so it is reused from release to release.
    cargoArtifacts = craneLib.buildDepsOnly ((builtins.removeAttrs common [ "src" ]) // {
      dummySrc = depsSrc;
      version = "0.0.0";
    });
  })

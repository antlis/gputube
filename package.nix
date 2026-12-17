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
, webkitgtk_4_1
, gtk3
, gst_all_1
, mpv
, yt-dlp
, deno
, mpvScripts
, withShaka ? false
  # crane's library (the flake passes it): it builds the dependencies as a derivation of their own,
  # so a new version of this app recompiles only this crate. Without it (default.nix) everything
  # is built in one go.
, craneLib ? null
}:
let
  # gstreamer's default output is its -bin output (no plugins); the plugins and libraries are in
  # its out output. Without coreelements from out, WebKitWebProcess segfaults creating the video sink.
  gstInputs = with gst_all_1; [
    gstreamer.out gst-plugins-base gst-plugins-good gst-plugins-bad gst-libav
  ];

  buildInputs = [
    fontconfig freetype libxkbcommon wayland vulkan-loader libglvnd
    libxcb libx11 libxcursor libxi libxrandr
    openssl zstd alsa-lib
  ] ++ lib.optionals withShaka ([ webkitgtk_4_1 gtk3 ] ++ gstInputs);

  gstPluginPath = lib.makeSearchPath "lib/gstreamer-1.0" gstInputs;
  # rustPlatform.buildRustPackage reads cargoBuildFlags; crane reads cargoBuildExtraArgs.
  shakaBuildFlags = lib.optionalString withShaka "--features shaka";

  common = {
    pname = "gputube";
    version = (lib.importTOML ./Cargo.toml).package.version;

    src = lib.fileset.toSource {
      root = ./.;
      fileset = lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./src ./assets ./packaging ./vendor ];
    };

    # There are no automated tests; running them would also compile the whole test profile.
    doCheck = false;
    cargoBuildFlags = lib.optionals withShaka [ "--features" "shaka" ];

    nativeBuildInputs = [ pkg-config cmake clang makeWrapper ];
    inherit buildInputs;
  };

  # What the dependency build sees: the two manifests with the app's own version replaced, and an
  # empty main.rs for crane to put a dummy program in. Releases only change that version, so this
  # (and with it the compiled dependencies) stays the same derivation until Cargo.lock changes
  # something else.
  depsSrc = runCommand "gputube-deps-src" { } ''
    mkdir -p $out/src
    touch $out/src/main.rs
    cp -r ${./vendor} $out/vendor
    sed '0,/^version = ".*"/s//version = "0.0.0"/' ${./Cargo.toml} > $out/Cargo.toml
    sed '/^name = "gputube"$/{n;s/.*/version = "0.0.0"/}' ${./Cargo.lock} > $out/Cargo.lock
  '';

  # The app runs mpv and yt-dlp (which needs deno for YouTube's JavaScript challenges) as programs,
  # and gpui loads Vulkan and the window system libraries at run time. Under Wayland the app also plays
  # the video itself, through libmpv (GPUTUBE_LIBMPV) and EGL (libglvnd). SponsorBlock is a script mpv loads.
  rest = {
    postInstall = ''
      install -Dm644 packaging/gputube.desktop $out/share/applications/gputube.desktop
      install -Dm644 packaging/gputube.svg $out/share/icons/hicolor/scalable/apps/gputube.svg
      wrapProgram $out/bin/gputube \
        --prefix PATH : ${lib.makeBinPath [ mpv yt-dlp deno ]} \
        --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath buildInputs} \
        ${lib.optionalString withShaka "--prefix GST_PLUGIN_SYSTEM_PATH_1_0 : ${gstPluginPath}"} \
        --set-default GPUTUBE_LIBMPV ${mpv}/lib/libmpv.so.2 \
        --set-default GPUTUBE_SPONSORBLOCK ${mpvScripts.sponsorblock-minimal}/share/mpv/scripts/sponsorblock_minimal.lua
      ${lib.optionalString withShaka ''
        if grep -aqF 'Shaka/SABR is not enabled in this build' $out/bin/.gputube-wrapped; then
          echo "gputube-shaka was built without the shaka Cargo feature" >&2
          exit 1
        fi
      ''}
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
  rustPlatform.buildRustPackage (common // rest // { cargoLock.lockFile = ./Cargo.lock; })
else
  craneLib.buildPackage (common // rest // {
    cargoBuildExtraArgs = shakaBuildFlags;
    # Compiled from depsSrc (see above), so it is reused from release to release.
    cargoArtifacts = craneLib.buildDepsOnly (common // {
      src = depsSrc;
      version = "0.0.0";
      cargoBuildExtraArgs = shakaBuildFlags;
    });
  })

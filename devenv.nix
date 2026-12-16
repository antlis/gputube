{ pkgs, lib, ... }:

let
  runtimeLibraries = with pkgs; [
    fontconfig
    freetype
    libxkbcommon
    wayland
    vulkan-loader
    libglvnd

    libxcb
    libx11
    libxcursor
    libxi
    libxrandr

    openssl
    zstd
    alsa-lib
    mpv-unwrapped
    # Shaka/SABR backend webview (WebKitGTK via wry) and the codecs' GStreamer plugins.
    webkitgtk_4_1
    gtk3
    gst_all_1.gstreamer
    gst_all_1.gst-plugins-base
    gst_all_1.gst-plugins-good
    gst_all_1.gst-plugins-bad
    gst_all_1.gst-libav
  ];
in
{
  packages = with pkgs; [
    # Rust toolchain
    rustc
    cargo
    rustfmt
    clippy
    rust-analyzer

    # Build tools
    pkg-config
    cmake
    clang
    llvm

    # OpenSSL runtime and development files
    openssl
    openssl.dev

    # Development tools
    cargo-watch
    bacon
    git
    gdb

    # GPUTube dependencies
    mpv-unwrapped
    yt-dlp
    deno
  ] ++ runtimeLibraries;

  env = {
    # Native runtime libraries for GPUI, mpv and the Shaka webview (dynamic loader)
    LD_LIBRARY_PATH = lib.makeLibraryPath runtimeLibraries;
    GST_PLUGIN_SYSTEM_PATH_1_0 = lib.makeSearchPath "lib/gstreamer-1.0" (with pkgs.gst_all_1; [
      gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad gst-libav
    ]);

    # Link-time search path so ld can resolve -lxcb, -lxkbcommon, -lxkbcommon-x11
    LIBRARY_PATH = lib.makeLibraryPath runtimeLibraries;

    # OpenSSL headers and libraries are in separate Nix outputs
    OPENSSL_INCLUDE_DIR = "${pkgs.openssl.dev}/include";
    OPENSSL_LIB_DIR = "${pkgs.openssl.out}/lib";

    # GPUTube libmpv location
    GPUTUBE_LIBMPV = "${pkgs.mpv-unwrapped}/lib/libmpv.so.2";

    RUST_BACKTRACE = "1";
  };

  scripts = {
    # Watch, rebuild, and restart when source files change
    dev.exec = ''
      cargo watch \
        --watch src \
        --watch Cargo.toml \
        --watch Cargo.lock \
        --clear \
        -x run
    '';

    run.exec = "cargo run";
    build.exec = "cargo build";
    build-release.exec = "cargo build --release";
    check.exec = "cargo check";

    lint.exec = ''
      cargo clippy --all-targets --all-features -- -D warnings
    '';

    fmt.exec = "cargo fmt --all";
    test.exec = "cargo test";
  };
}

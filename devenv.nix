{ pkgs, lib, ... }:

let
  runtimeLibraries = with pkgs; [
    fontconfig
    freetype
    libxkbcommon
    wayland
    vulkan-loader
    libglvnd

    xorg.libxcb
    xorg.libX11
    xorg.libXcursor
    xorg.libXi
    xorg.libXrandr

    openssl
    zstd
    alsa-lib
    mpv-unwrapped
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
    # Native runtime libraries for GPUI and mpv (dynamic loader)
    LD_LIBRARY_PATH = lib.makeLibraryPath runtimeLibraries;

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

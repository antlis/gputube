#!/usr/bin/env bash
# Assembles the self-contained Windows distribution from the exe the workflow just built:
#
#   packaging/windows/stage.sh 0.49.0 target/x86_64-pc-windows-msvc/release/gputube.exe
#
# Writes the portable zip, the Inno Setup installer and their .sha256 files into the current
# directory. Needs curl, unzip, sha256sum, 7-Zip and Inno Setup. Dependency pins are below; change
# their hashes with them.
set -euo pipefail

version=${1:?usage: stage.sh VERSION EXE}
exe=$(readlink -f "${2:?usage: stage.sh VERSION EXE}")
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
out=$(pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Pinned so a release can be rebuilt. yt-dlp updates itself in the data folder after install.
mpv_release=20261111
mpv_commit=bcde6b93cca4d128d84e1a60d1a6db2cd81c889e
ffmpeg_commit=cd4e96eb3
ytdlp_version=2026.11.23
deno_version=v2.9.8

mpv_archive="mpv-x86_64-${mpv_release}-git-${mpv_commit:0:10}.7z"
ffmpeg_archive="ffmpeg-x86_64-git-${ffmpeg_commit}.7z"
deno_archive="deno-x86_64-pc-windows-msvc.zip"
name="gputube-${version}-x86_64-windows"
stage="$work/$name"

mkdir -p "$stage/runtime/yt-dlp" "$stage/runtime/mpv" "$stage/runtime/ffmpeg" "$stage/runtime/deno" "$stage/licenses"

get() { curl -fsSL --retry 3 -o "$2" "$1"; }
check() { printf '%s  %s\n' "$1" "$2" | sha256sum -c - >/dev/null; }
winpath() { cygpath -w "$1" 2>/dev/null || printf '%s' "$1"; }

sevenz=$(command -v 7z || true)
if [ -z "$sevenz" ]; then
  for candidate in "/c/Program Files/7-Zip/7z.exe" "/c/Program Files (x86)/7-Zip/7z.exe"; do
    [ -x "$candidate" ] && sevenz=$candidate && break
  done
fi
[ -n "$sevenz" ] || { echo "7z not found; install 7-Zip" >&2; exit 1; }

iscc=$(command -v iscc || true)
if [ -z "$iscc" ]; then
  for candidate in "/c/Program Files (x86)/Inno Setup 6/ISCC.exe" "/c/Program Files/Inno Setup 6/ISCC.exe"; do
    [ -x "$candidate" ] && iscc=$candidate && break
  done
fi
[ -n "$iscc" ] || { echo "ISCC.exe not found; install Inno Setup 6" >&2; exit 1; }

cd "$work"

# mpv and ffmpeg: complete builds, including the DLLs and license files each one ships.
get "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/${mpv_release}/${mpv_archive}" "$mpv_archive"
check f259b5fd4b5c395617c948a4fadcdf55bba1c5282fb7c13e88626b3f71072baf "$mpv_archive"
get "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/${mpv_release}/${ffmpeg_archive}" "$ffmpeg_archive"
check b943ccb7b7760fd5d2c449ebcbedaac5ce85b64437a9d877af0761ba402ed118 "$ffmpeg_archive"

collect_licenses() {
  local from=$1 prefix=$2 file base
  while IFS= read -r -d '' file; do
    base=$(basename "$file")
    cp "$file" "$stage/licenses/${prefix}-${base}"
  done < <(find "$from" -maxdepth 2 -type f \( -iname 'license*' -o -iname 'copying*' -o -iname 'copyright*' \) -print0)
}

unpack_to() {
  local archive=$1 want=$2 dest=$3 extracted found
  extracted="$work/extract-$(basename "$archive" .7z)"
  mkdir -p "$extracted"
  "$sevenz" x -y -o"$(winpath "$extracted")" "$(winpath "$archive")" >/dev/null
  found=$(find "$extracted" -type f -iname "$want" | head -1)
  [ -n "$found" ] || { echo "$want not found in $archive" >&2; exit 1; }
  cp -R "$(dirname "$found")/." "$dest/"
  collect_licenses "$extracted" "$(basename "$dest")"
  rm -rf "$extracted"
}

unpack_to "$mpv_archive" mpv.exe "$stage/runtime/mpv"
unpack_to "$ffmpeg_archive" ffmpeg.exe "$stage/runtime/ffmpeg"

# yt-dlp's own executable needs no Python.
get "https://github.com/yt-dlp/yt-dlp/releases/download/${ytdlp_version}/yt-dlp.exe" yt-dlp.exe
check 622ed48023cac1daa52a3bf3a6ac38f03514de214b5f0fa069389fd0f6d17e5c yt-dlp.exe
mv yt-dlp.exe "$stage/runtime/yt-dlp/"

# deno is yt-dlp's JavaScript runtime for YouTube's challenges.
get "https://github.com/denoland/deno/releases/download/${deno_version}/${deno_archive}" "$deno_archive"
check cba84b26e0df5ae7f74fc66b86a95b866872a86292ebd84fa1e959927edd93bf "$deno_archive"
"$sevenz" x -y -o"$(winpath "$work/deno")" "$(winpath "$deno_archive")" deno.exe >/dev/null
mv "$work/deno/deno.exe" "$stage/runtime/deno/"

# Notices for what we ship, beside the license files the builds brought with them.
cp "$here/NOTICE.md" "$stage/licenses/NOTICE.md"
get "https://raw.githubusercontent.com/yt-dlp/yt-dlp/${ytdlp_version}/LICENSE" "$stage/licenses/yt-dlp-LICENSE"
get "https://raw.githubusercontent.com/yt-dlp/yt-dlp/${ytdlp_version}/THIRD_PARTY_LICENSES.txt" "$stage/licenses/yt-dlp-THIRD_PARTY_LICENSES.txt"
for license in Copyright LICENSE.GPL LICENSE.LGPL; do
  get "https://raw.githubusercontent.com/mpv-player/mpv/${mpv_commit}/${license}" "$stage/licenses/mpv-${license}"
done

cp "$exe" "$stage/gputube.exe"
cp "$repo/packaging/sabr-probe.LICENSE" "$stage/licenses/"
cp "$(dirname "$exe")/sabr-probe.exe" "$stage/sabr-probe.exe"
cp "$repo/LICENSE" "$repo/README.md" "$repo/CHANGELOG.md" "$stage/"

# Portable zip: the same files, for people who don't want an installer.
powershell.exe -NoProfile -Command "Compress-Archive -Force -Path '$(winpath "$stage")' -DestinationPath '$(winpath "$out/$name.zip")'"
(cd "$out" && sha256sum "$name.zip" > "$name.zip.sha256")

# Installer: shortcuts, uninstaller and the same private runtime folder.
setup="gputube-${version}-setup-x86_64.exe"
"$iscc" //DAppVersion="$version" //DStageDir="$(winpath "$stage")" //DOutputDir="$(winpath "$out")" "$(winpath "$here/installer.iss")"
(cd "$out" && sha256sum "$setup" > "$setup.sha256")

echo "built $out/$name.zip and $out/$setup"

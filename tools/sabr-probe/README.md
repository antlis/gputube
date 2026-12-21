# Native SABR experiment

Run `rtk cargo run --locked --manifest-path tools/sabr-probe/Cargo.toml -- VIDEO_ID`
with an 11-character public VOD ID. Requires Rust 1.95 or later and a C compiler.
The probe contacts YouTube anonymously using the library's network settings.
It does not load the app's account or network configuration. Only use it where
direct access is intended. It prints timing and format information for one piece
per track. An index signature alone does not establish a seekable timeline.

The separate Cargo project isolates the upstream QuickJS dependency from the
app and keeps the default build unchanged. The manifest pins the MIT-licensed
[innertube-rs](https://github.com/moderntube/innertube-rs) dependency. Its
transitive dependencies and source revisions are recorded in Cargo.lock.

During initial testing two public videos failed during bootstrap. The upstream
client reported a player script failure before media delivery. A successful
build or offline test does not demonstrate current YouTube compatibility.

Use `--index` in place of the ID and pipe an indexed WebM or fragmented MP4
file to stdin for an offline index check. This reads at most 8 MiB from the
beginning of the stream. WebM needs a finite Segment size and Cues before the
clusters. MP4 needs a global, flat sidx before the fragments.

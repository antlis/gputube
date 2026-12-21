//! Everything that talks to YouTube, mpv, the cast receivers, the network or the disk, and has no GPUI in it.

pub(crate) mod account;
pub(crate) mod auth;
pub(crate) mod cast;
pub(crate) mod cli;
pub(crate) mod dearrow;
pub(crate) mod http;
pub(crate) mod import;
pub(crate) mod jsc;
pub(crate) mod keybindings;
pub(crate) mod links;
pub(crate) mod oauth;
pub(crate) mod mpv;
#[cfg(feature = "native-sabr")]
pub(crate) mod native_sabr;
pub(crate) mod player;
pub(crate) mod prefetch;
pub(crate) mod proxy;
#[cfg(feature = "shaka")]
pub(crate) mod shaka;
pub(crate) mod store;
pub(crate) mod storyboard;
pub(crate) mod stream;
pub(crate) mod thumbs;
pub(crate) mod tools;
pub(crate) mod yt;
pub(crate) mod ytdlp_update;

//! Everything that talks to YouTube, mpv, the cast receivers, the network or the disk, and has no GPUI in it.

pub(crate) mod accent;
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
pub(crate) mod media_preload;
pub(crate) mod mpv;
pub(crate) mod native_sabr;
pub(crate) mod player;
pub(crate) mod prefetch;
pub(crate) mod proxy;
pub(crate) mod sponsorblock;
pub(crate) mod store;
pub(crate) mod storyboard;
pub(crate) mod stream;
pub(crate) mod thumbs;
pub(crate) mod tools;
pub(crate) mod yt;
pub(crate) mod ytdlp_update;

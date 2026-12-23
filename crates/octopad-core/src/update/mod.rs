//! The signed update feed: verify the manifest, decide what to offer, download
//! and check assets. Everything here is ported from `octopad_update/` in the
//! Python app and must accept the files that app accepts.

#[cfg(target_os = "linux")]
mod deb;
pub mod download;
pub mod feed;
pub mod keys;
pub mod manifest;
pub mod ota;
pub mod runtime;
pub mod usb;

//! Which media a room participant may publish.

use super::{SHARE_SCREEN, USE_CAMERA};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaSource {
    Microphone,
    Camera,
    ScreenShare,
}

/// Sources a caller may publish, given their effective permissions in the room.
/// With video turned off for the instance, everyone is audio only.
pub fn publish_sources(video_enabled: bool, permissions: u64) -> Vec<MediaSource> {
    let mut sources = vec![MediaSource::Microphone];
    if !video_enabled {
        return sources;
    }
    if permissions & USE_CAMERA != 0 {
        sources.push(MediaSource::Camera);
    }
    if permissions & SHARE_SCREEN != 0 {
        sources.push(MediaSource::ScreenShare);
    }
    sources
}

#[cfg(test)]
mod tests;

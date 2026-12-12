use super::*;
use crate::communities::{ALL_PERMISSIONS, CONNECT_VOICE};

#[test]
fn video_off_leaves_only_the_microphone() {
    assert_eq!(
        publish_sources(false, ALL_PERMISSIONS),
        [MediaSource::Microphone]
    );
}

#[test]
fn camera_and_screen_share_are_granted_separately() {
    assert_eq!(
        publish_sources(true, CONNECT_VOICE),
        [MediaSource::Microphone]
    );
    assert_eq!(
        publish_sources(true, CONNECT_VOICE | USE_CAMERA),
        [MediaSource::Microphone, MediaSource::Camera]
    );
    assert_eq!(
        publish_sources(true, CONNECT_VOICE | SHARE_SCREEN),
        [MediaSource::Microphone, MediaSource::ScreenShare]
    );
}

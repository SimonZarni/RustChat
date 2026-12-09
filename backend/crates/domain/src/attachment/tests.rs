use super::*;

#[test]
fn file_names_keep_only_the_leaf_and_reject_control_characters() {
    assert_eq!(
        safe_file_name(r"C:\uploads\report.pdf").unwrap(),
        "report.pdf"
    );
    assert_eq!(safe_file_name("../report.pdf").unwrap(), "report.pdf");
    assert!(safe_file_name("  ").is_err());
    assert!(safe_file_name("report\n.pdf").is_err());
    assert!(safe_file_name(&"x".repeat(121)).is_err());
}

#[test]
fn requested_types_are_allowlisted() {
    assert_eq!(requested_media_type(" IMAGE/PNG ").unwrap(), "image/png");
    assert_eq!(
        requested_media_type("application/octet-stream"),
        Err(AttachmentError::UnsupportedType)
    );
    assert_eq!(
        requested_media_type("text/html"),
        Err(AttachmentError::UnsupportedType)
    );
}

#[test]
fn content_signatures_are_detected_without_trusting_extensions() {
    assert_eq!(
        sniff_media_type(b"\x89PNG\r\n\x1a\nrest"),
        Some("image/png")
    );
    assert_eq!(sniff_media_type(&[0xff, 0xd8, 0xff, 0]), Some("image/jpeg"));
    assert_eq!(sniff_media_type(b"GIF89a"), Some("image/gif"));
    assert_eq!(sniff_media_type(b"%PDF-1.7"), Some("application/pdf"));
    assert_eq!(sniff_media_type(b"<script>"), Some("text/plain"));
    assert_eq!(sniff_media_type(b"\0not text"), None);
}

#[test]
fn only_raster_images_are_previewable() {
    for allowed in ["image/png", "image/jpeg", "image/gif", "image/webp"] {
        assert!(is_previewable_image(allowed));
    }
    for denied in [
        "image/svg+xml",
        "application/pdf",
        "text/plain",
        "text/html",
    ] {
        assert!(!is_previewable_image(denied));
    }
}

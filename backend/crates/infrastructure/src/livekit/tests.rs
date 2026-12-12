use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
};
use uuid::Uuid;

use super::*;

/// Answers one request with `status` and `body`, and returns what was sent.
async fn fake(status: &'static str, body: &'static str) -> (LiveKitRooms, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut chunk = [0; 4096];
        // The body is JSON, so the request is complete once it closes its object.
        while !request.ends_with(b"}") {
            let read = stream.read(&mut chunk).await.unwrap();
            assert!(read > 0, "request ended early");
            request.extend_from_slice(&chunk[..read]);
        }
        let response = format!(
            "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
        String::from_utf8(request).unwrap()
    });
    let rooms = LiveKitRooms::new(&url, "test-key", "test-secret-with-enough-entropy").unwrap();
    (rooms, server)
}

#[tokio::test]
async fn permissions_are_replaced_with_the_named_sources() {
    let (rooms, server) = fake("200 OK", "{}").await;
    let user = UserId::from_uuid(Uuid::now_v7());
    rooms
        .set_publish_sources("rustchat-room", user, &[MediaSource::Microphone])
        .await
        .unwrap();
    let request = server.await.unwrap();
    assert!(request.starts_with("POST /twirp/livekit.RoomService/UpdateParticipant "));
    assert!(request.contains("authorization: Bearer "));
    let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body["identity"], user.as_uuid().to_string());
    assert_eq!(
        body["permission"]["canPublishSources"],
        json!(["MICROPHONE"])
    );
}

#[tokio::test]
async fn an_empty_source_list_is_never_sent() {
    let rooms = LiveKitRooms::new("http://127.0.0.1:1", "key", "secret").unwrap();
    let user = UserId::from_uuid(Uuid::now_v7());
    let refused = rooms.set_publish_sources("room", user, &[]).await;
    assert!(matches!(refused, Err(AppError::Internal(_))));
}

#[tokio::test]
async fn camera_and_screen_tracks_are_counted() {
    let (rooms, _server) = fake(
        "200 OK",
        r#"{"participants":[{"tracks":[{"source":"CAMERA"},{"source":"MICROPHONE"}]},{"tracks":[{"source":"SCREEN_SHARE"}]},{}]}"#,
    )
    .await;
    assert_eq!(rooms.video_streams("room").await.unwrap(), 2);
}

#[tokio::test]
async fn a_missing_room_is_empty_and_a_server_error_is_reported() {
    let (rooms, _server) = fake("404 Not Found", "{}").await;
    assert_eq!(rooms.video_streams("room").await.unwrap(), 0);
    let (rooms, _server) = fake("500 Internal Server Error", "{}").await;
    assert!(matches!(
        rooms.video_streams("room").await,
        Err(AppError::VoiceServerUnreachable(_))
    ));
}

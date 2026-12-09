use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn probe(status: &str) -> (bool, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let response = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut chunk = [0u8; 1024];
        while !request.ends_with(b"\r\n\r\n") && request.len() < 16384 {
            let count = stream.read(&mut chunk).await.unwrap();
            if count == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..count]);
        }
        stream.write_all(response.as_bytes()).await.unwrap();
        String::from_utf8(request).unwrap()
    });
    let storage = S3AttachmentStorage::new(
        &format!("http://{address}"),
        "test-region",
        "test-key",
        "test-secret",
        "test-bucket",
    );
    let ready = tokio::time::timeout(Duration::from_secs(5), storage.bucket_ready())
        .await
        .unwrap();
    (ready, server.await.unwrap())
}

#[tokio::test]
async fn bucket_probe_is_signed_and_rejects_denied_access() {
    let (ready, request) = probe("200 OK").await;
    assert!(ready);
    assert!(request.starts_with("HEAD /test-bucket"));
    assert!(
        request
            .to_lowercase()
            .contains("authorization: aws4-hmac-sha256")
    );
    let (ready, _) = probe("403 Forbidden").await;
    assert!(!ready);
}

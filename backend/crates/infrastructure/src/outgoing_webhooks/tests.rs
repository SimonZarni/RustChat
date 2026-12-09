use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[test]
fn rejects_private_reserved_and_non_https_destinations() {
    for value in [
        "http://example.com/",
        "https://127.0.0.1/",
        "https://[::1]/",
        "https://localhost/",
        "https://user@example.com/",
        "https://169.254.169.254/",
    ] {
        assert!(valid_url(value).is_err(), "{value}");
    }
    for value in [
        "10.0.0.1",
        "100.64.0.1",
        "192.168.1.1",
        "198.51.100.1",
        "::1",
        "::ffff:127.0.0.1",
        "2001:db8::1",
    ] {
        assert!(!public_ip(value.parse().unwrap()), "{value}");
    }
    assert!(public_ip("8.8.8.8".parse().unwrap()));
    assert!(valid_url("https://example.com/events").is_ok());
}
#[test]
fn signs_timestamp_and_exact_body() {
    let key = std::array::from_fn(|i| i as u8);
    assert_eq!(
        sign(&key, "123", b"hello").unwrap(),
        "ZJRKN_CJJ8ED3cMH-5NDzEUE1gIfcBP__t48LEu5cyA"
    );
    assert_ne!(
        sign(&key, "123", b"hello").unwrap(),
        sign(&key, "124", b"hello").unwrap()
    );
}
#[tokio::test]
async fn request_contains_verifiable_signature_and_stable_delivery_id() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let receive = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 2048];
        while !bytes.ends_with(b"{\"data\":1}") {
            let n = tokio::time::timeout(Duration::from_secs(5), socket.read(&mut chunk))
                .await
                .unwrap()
                .unwrap();
            assert!(n > 0 && bytes.len() + n <= 8192);
            bytes.extend_from_slice(&chunk[..n]);
        }
        socket
            .write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
        String::from_utf8(bytes).unwrap()
    });
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://unused:unused@127.0.0.1/unused")
        .unwrap();
    let service = PgOutgoingWebhooks::new(pool, [7; 32]);
    let id = Uuid::now_v7();
    let hook = Uuid::now_v7();
    let body = b"{\"data\":1}";
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let status = service
        .send_request(
            &client,
            format!("http://{address}/hook").parse().unwrap(),
            hook,
            id,
            body,
        )
        .await;
    assert_eq!(status, Some(204));
    let request = receive.await.unwrap();
    let header = |name: &str| {
        request
            .lines()
            .find_map(|line| {
                line.split_once(':')
                    .filter(|(key, _)| key.eq_ignore_ascii_case(name))
                    .map(|(_, value)| value.trim())
            })
            .unwrap()
    };
    assert_eq!(header("x-rustchat-delivery"), id.to_string());
    assert_eq!(
        header("x-rustchat-signature"),
        format!(
            "v1={}",
            sign(
                &service.signing_key(hook).unwrap(),
                header("x-rustchat-timestamp"),
                body
            )
            .unwrap()
        )
    );
    assert!(request.ends_with(std::str::from_utf8(body).unwrap()));
}

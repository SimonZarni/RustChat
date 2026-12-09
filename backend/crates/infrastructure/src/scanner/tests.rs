use super::*;

/// Minimal clamd stand-in: consumes the command and chunks, then replies.
async fn fake_daemon(mut socket: tokio::io::DuplexStream, reply: &'static [u8]) -> Vec<u8> {
    let mut command = [0_u8; 10];
    socket.read_exact(&mut command).await.unwrap();
    assert_eq!(&command, b"zINSTREAM\0");
    let mut received = Vec::new();
    loop {
        let mut length = [0_u8; 4];
        socket.read_exact(&mut length).await.unwrap();
        let length = u32::from_be_bytes(length) as usize;
        if length == 0 {
            break;
        }
        let mut data = vec![0_u8; length];
        socket.read_exact(&mut data).await.unwrap();
        received.extend_from_slice(&data);
    }
    socket.write_all(reply).await.unwrap();
    socket.shutdown().await.unwrap();
    received
}

async fn run(payload: Vec<u8>, reply: &'static [u8]) -> (Result<ScanVerdict, AppError>, Vec<u8>) {
    let (client, server) = tokio::io::duplex(1024);
    let daemon = tokio::spawn(fake_daemon(server, reply));
    let object: AttachmentReader = Box::new(std::io::Cursor::new(payload));
    let verdict = scan_stream(client, object).await;
    (verdict, daemon.await.unwrap())
}

#[tokio::test]
async fn streams_the_whole_object_in_bounded_chunks_and_accepts_ok() {
    let payload = vec![7_u8; CHUNK_BYTES * 2 + 5];
    let (verdict, received) = run(payload.clone(), b"stream: OK\0").await;
    assert_eq!(verdict.unwrap(), ScanVerdict::Clean);
    assert_eq!(received, payload);
}

#[tokio::test]
async fn reports_detections() {
    let (verdict, _) = run(b"eicar".to_vec(), b"stream: Eicar-Signature FOUND\0").await;
    assert_eq!(verdict.unwrap(), ScanVerdict::Infected);
}

#[tokio::test]
async fn daemon_errors_and_garbage_are_not_treated_as_clean() {
    for reply in [
        &b"INSTREAM size limit exceeded. ERROR\0"[..],
        b"",
        b"anything else\0",
    ] {
        let (verdict, _) = run(b"data".to_vec(), reply).await;
        assert!(verdict.is_err(), "{reply:?}");
    }
}

#[tokio::test]
async fn unreachable_daemon_is_an_error() {
    let scanner = ClamAvScanner::new("127.0.0.1:1", Duration::from_secs(2));
    let object: AttachmentReader = Box::new(std::io::Cursor::new(b"x".to_vec()));
    assert!(scanner.scan(object).await.is_err());
}

//! ClamAV (clamd) malware scanning over the INSTREAM protocol.
//!
//! Objects are streamed to the daemon in bounded chunks; nothing is buffered
//! whole. Every failure other than an explicit "OK" verdict is surfaced as an
//! error so the application can fail closed.

use std::time::Duration;

use async_trait::async_trait;
use rustchat_application::{
    error::AppError,
    ports::{AttachmentReader, AttachmentScanner, ScanVerdict},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

const CHUNK_BYTES: usize = 64 * 1024;
const MAX_REPLY_BYTES: u64 = 1024;

#[derive(Clone)]
pub struct ClamAvScanner {
    address: String,
    deadline: Duration,
}

impl ClamAvScanner {
    /// `address` is a `host:port` for clamd's TCP socket.
    pub fn new(address: impl Into<String>, deadline: Duration) -> Self {
        Self {
            address: address.into(),
            deadline,
        }
    }
}

#[async_trait]
impl AttachmentScanner for ClamAvScanner {
    async fn scan(&self, object: AttachmentReader) -> Result<ScanVerdict, AppError> {
        let run = async {
            let stream = TcpStream::connect(&self.address)
                .await
                .map_err(AppError::internal)?;
            scan_stream(stream, object).await
        };
        timeout(self.deadline, run)
            .await
            .map_err(|_| AppError::internal("malware scan timed out"))?
    }
}

async fn scan_stream<S>(
    mut stream: S,
    mut object: AttachmentReader,
) -> Result<ScanVerdict, AppError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    stream
        .write_all(b"zINSTREAM\0")
        .await
        .map_err(AppError::internal)?;
    let mut chunk = vec![0_u8; CHUNK_BYTES];
    loop {
        let read = object.read(&mut chunk).await.map_err(AppError::internal)?;
        if read == 0 {
            break;
        }
        // clamd may close early (for example, its size limit). Stop sending and
        // read whatever reply it produced rather than failing on the broken pipe.
        let length = u32::try_from(read).map_err(AppError::internal)?;
        if stream.write_all(&length.to_be_bytes()).await.is_err()
            || stream.write_all(&chunk[..read]).await.is_err()
        {
            break;
        }
    }
    let _ = stream.write_all(&0_u32.to_be_bytes()).await;
    let _ = stream.flush().await;

    let mut reply = Vec::new();
    (&mut stream)
        .take(MAX_REPLY_BYTES)
        .read_to_end(&mut reply)
        .await
        .map_err(AppError::internal)?;
    parse_reply(&reply)
}

fn parse_reply(reply: &[u8]) -> Result<ScanVerdict, AppError> {
    let text = String::from_utf8_lossy(reply);
    let text = text.trim_end_matches(['\0', '\n', '\r', ' ']);
    if text.ends_with(" FOUND") {
        Ok(ScanVerdict::Infected)
    } else if text == "stream: OK" {
        Ok(ScanVerdict::Clean)
    } else {
        Err(AppError::internal(format!(
            "unexpected scanner reply: {}",
            text.chars().take(120).collect::<String>()
        )))
    }
}

#[cfg(test)]
mod tests {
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

    async fn run(
        payload: Vec<u8>,
        reply: &'static [u8],
    ) -> (Result<ScanVerdict, AppError>, Vec<u8>) {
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
}

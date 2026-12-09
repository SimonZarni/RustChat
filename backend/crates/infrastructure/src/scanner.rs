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
mod tests;

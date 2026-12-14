use std::{net::SocketAddr, sync::Arc, time::Duration};

use anyhow::Result;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::LocalSet,
    time::timeout,
};
use zumic::{
    network::connection::{ConnectionConfig, ConnectionManager},
    InMemoryStore, StorageEngine,
};

#[allow(clippy::arc_with_non_send_sync)]
fn test_config() -> (Arc<StorageEngine>, Arc<ConnectionManager>) {
    let config = ConnectionConfig {
        read_timeout: Duration::from_secs(1),
        write_timeout: Duration::from_secs(1),
        idle_timeout: Duration::from_secs(5),
        max_connections: 100,
        max_connections_per_ip: 10,
        read_buffer_size: 8192,
        ..ConnectionConfig::default()
    };

    let engine = Arc::new(StorageEngine::Memory(InMemoryStore::new()));
    let manager = Arc::new(ConnectionManager::new(config));

    (engine, manager)
}

async fn spawn_server() -> Result<(
    SocketAddr,
    tokio::task::JoinHandle<()>,
    Arc<ConnectionManager>,
)> {
    let (engine, manager) = test_config();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let manager_clone = manager.clone();
    let handle = tokio::task::spawn_local(async move {
        if let Ok((socket, peer)) = listener.accept().await {
            let _ = manager_clone.handle_connection(socket, peer, engine).await;
        }
    });

    Ok((addr, handle, manager))
}

async fn read_until_eof(mut stream: tokio::net::tcp::OwnedReadHalf) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 256];

    loop {
        match timeout(Duration::from_secs(2), stream.read(&mut buf)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
            Ok(Ok(n)) => out.extend_from_slice(&buf[..n]),
        }
    }

    out
}

async fn read_some(
    stream: &mut tokio::net::tcp::OwnedReadHalf,
    min: usize,
) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; 256];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);

    while out.len() < min && tokio::time::Instant::now() < deadline {
        let n = timeout(Duration::from_millis(500), stream.read(&mut buf)).await??;

        if n == 0 {
            break;
        }

        out.extend_from_slice(&buf[..n]);
    }

    Ok(out)
}

#[tokio::test(flavor = "current_thread")]
async fn test_legacy_client_without_hello_can_use_commands() -> Result<()> {
    let local = LocalSet::new();

    local
        .run_until(async {
            let (addr, server, _manager) = spawn_server().await?;
            let mut client = TcpStream::connect(addr).await?;

            client.write_all(b"PING\r\n").await?;

            let mut buf = [0u8; 64];
            let n = timeout(Duration::from_secs(1), client.read(&mut buf)).await??;

            assert_eq!(&buf[..n], b"+PONG\r\n");

            client.write_all(b"QUIT\r\n").await?;

            let n = timeout(Duration::from_secs(1), client.read(&mut buf)).await??;

            assert_eq!(&buf[..n], b"+OK\r\n");

            server.await?;

            Ok::<(), anyhow::Error>(())
        })
        .await
}

#[tokio::test(flavor = "current_thread")]
async fn test_unknown_future_version_hello_is_rejected() -> Result<()> {
    let local = LocalSet::new();
    local
        .run_until(async {
            let (addr, server, _manager) = spawn_server().await?;
            let stream = TcpStream::connect(addr).await?;
            let (read_half, mut write_half) = stream.into_split();

            // HELLO 3 5 7
            write_half
                .write_all(b"*4\r\n+HELLO\r\n:3\r\n:5\r\n:7\r\n")
                .await?;

            let response = read_until_eof(read_half).await;
            let text = String::from_utf8_lossy(&response);

            assert!(
                text.starts_with("-NOPROTO "),
                "unexpected response: {text:?}"
            );
            assert!(
                text.contains("no common protocol version"),
                "unexpected response: {text:?}"
            );
            assert!(
                text.contains("server 1..=2"),
                "server range missing: {text:?}"
            );

            server.await?;

            Ok::<(), anyhow::Error>(())
        })
        .await
}

#[tokio::test(flavor = "current_thread")]
async fn test_malformed_hello_is_rejected() -> Result<()> {
    let local = LocalSet::new();
    local
        .run_until(async {
            let (addr, server, _manager) = spawn_server().await?;
            let stream = TcpStream::connect(addr).await?;
            let (read_half, mut write_half) = stream.into_split();

            // HELLO "one" 2 3 - invalid version field.
            write_half
                .write_all(b"*4\r\n+HELLO\r\n+one\r\n:2\r\n:3\r\n")
                .await?;

            let response = read_until_eof(read_half).await;
            let text = String::from_utf8_lossy(&response);

            assert!(
                text.starts_with("-NOPROTO "),
                "unexpected response: {text:?}"
            );
            assert!(
                text.contains("invalid HELLO"),
                "unexpected response: {text:?}"
            );

            server.await?;

            Ok::<(), anyhow::Error>(())
        })
        .await
}

#[tokio::test(flavor = "current_thread")]
async fn test_duplicate_hello_is_rejected() -> Result<()> {
    let local = LocalSet::new();
    local
        .run_until(async {
            let (addr, server, _manager) = spawn_server().await?;
            let stream = TcpStream::connect(addr).await?;
            let (mut read_half, mut write_half) = stream.into_split();

            // First HELLO succeeds.
            write_half
                .write_all(b"*4\r\n+HELLO\r\n:1\r\n:2\r\n:3\r\n")
                .await?;

            let first = read_some(&mut read_half, 10).await?;
            let first_text = String::from_utf8_lossy(&first);

            assert_eq!(first_text, "*3\r\n+HELLO\r\n:2\r\n:3\r\n");

            // Second HELLO is rejected and closes the connection.
            write_half
                .write_all(b"*4\r\n+HELLO\r\n:1\r\n:2\r\n:3\r\n")
                .await?;

            let rest = read_until_eof(read_half).await;
            let text = String::from_utf8_lossy(&rest);

            assert!(
                text.starts_with("-NOPROTO "),
                "unexpected response: {text:?}"
            );
            assert!(
                text.contains("only allowed once"),
                "unexpected response: {text:?}"
            );

            server.await?;

            Ok::<(), anyhow::Error>(())
        })
        .await
}

#[tokio::test(flavor = "current_thread")]
async fn test_late_hello_after_command_is_rejected() -> Result<()> {
    let local = LocalSet::new();
    local
        .run_until(async {
            let (addr, server, _manager) = spawn_server().await?;
            let stream = TcpStream::connect(addr).await?;
            let (mut read_half, mut write_half) = stream.into_split();

            // A regular command before HELLO makes HELLO late.
            // GET missing -> $-1 (null bulk string)
            write_half
                .write_all(b"*2\r\n$3\r\nGET\r\n$7\r\nmissing\r\n")
                .await?;

            let first = read_some(&mut read_half, 5).await?;

            assert_eq!(&first, b"$-1\r\n");

            write_half
                .write_all(b"*4\r\n+HELLO\r\n:1\r\n:2\r\n:3\r\n")
                .await?;

            let rest = read_until_eof(read_half).await;
            let text = String::from_utf8_lossy(&rest);

            assert!(
                text.starts_with("-NOPROTO "),
                "unexpected response: {text:?}"
            );
            assert!(
                text.contains("only allowed once"),
                "unexpected response: {text:?}"
            );

            server.await?;

            Ok::<(), anyhow::Error>(())
        })
        .await
}

#[tokio::test(flavor = "current_thread")]
async fn test_truncated_hello_does_not_negotiate() -> Result<()> {
    let local = LocalSet::new();
    local
        .run_until(async {
            let (addr, server, _manager) = spawn_server().await?;
            let stream = TcpStream::connect(addr).await?;
            let (read_half, mut write_half) = stream.into_split();

            // Incomplete HELLO frame: missing final fields/terminator.
            write_half.write_all(b"*4\r\n+HELLO\r\n:1\r\n").await?;
            // Client gives up / closes its write side.
            write_half.shutdown().await?;

            let response = read_until_eof(read_half).await;
            let text = String::from_utf8_lossy(&response);

            assert!(
                !text.contains("+HELLO"),
                "server must not negotiate a truncated HELLO: {text:?}"
            );
            assert!(
                !text.contains("NOPROTO"),
                "a truncated frame is incomplete, not a protocol error: {text:?}"
            );

            server.await?;

            Ok::<(), anyhow::Error>(())
        })
        .await
}

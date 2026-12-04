use serde::Serialize;
use std::net::SocketAddr;
use tokio::net::UdpSocket;
use tracing::{info, warn};

const DISCOVER_REQUEST: &[u8] = b"TRANSFILE_DISCOVER_V1";

#[derive(Serialize)]
struct DiscoverReply {
    service: &'static str,
    version: u8,
    hostname: String,
    port: u16,
}

pub async fn run_discovery_responder(discovery_port: u16, http_port: u16) {
    let bind_addr = format!("0.0.0.0:{discovery_port}");
    let socket = match UdpSocket::bind(&bind_addr).await {
        Ok(s) => s,
        Err(e) => {
            warn!("UDP discovery disabled (could not bind {bind_addr}): {e}");
            return;
        }
    };
    let _ = socket.set_broadcast(true);
    info!("UDP discovery listening on {bind_addr}");

    let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows-PC".to_string());
    let mut buf = [0u8; 256];

    loop {
        match socket.recv_from(&mut buf).await {
            Ok((len, peer)) => {
                if &buf[..len] == DISCOVER_REQUEST {
                    let reply = DiscoverReply {
                        service: "transfile",
                        version: 1,
                        hostname: hostname.clone(),
                        port: http_port,
                    };
                    if let Ok(json) = serde_json::to_vec(&reply) {
                        let _ = send_reply(&socket, peer, &json).await;
                    }
                }
            }
            Err(e) => {
                warn!("UDP discovery recv error: {e}");
            }
        }
    }
}

async fn send_reply(socket: &UdpSocket, peer: SocketAddr, data: &[u8]) -> std::io::Result<usize> {
    socket.send_to(data, peer).await
}

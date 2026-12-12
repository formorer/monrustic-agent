//! Encrypted connection to the Monrustic server.
//!
//! The agent authenticates with the Noise protocol framework, using the same building blocks
//! as WireGuard: `Noise_IK_25519_ChaChaPoly_BLAKE2s` (Curve25519, ChaCha20-Poly1305, BLAKE2s).
//! The agent knows the server's static public key in advance; the first handshake message
//! carries the agent's static key and its hostname, both encrypted. The server answers only
//! when that host exists with this public key.
//!
//! Wire format: every Noise message is sent as a 2 byte big endian length followed by the
//! message. After the handshake, application messages are JSON documents prefixed with a 4 byte
//! big endian length, encrypted in chunks of at most 65519 bytes (one Noise message each).

use std::time::Duration;

use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{de::DeserializeOwned, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

pub const NOISE_PARAMS: &str = "Noise_IK_25519_ChaChaPoly_BLAKE2s";
/// Mixed into the handshake hash: both sides must speak the same protocol version.
const PROLOGUE: &[u8] = b"monrustic-agent/1";
/// Largest plaintext per Noise message (65535 minus the 16 byte authentication tag).
const CHUNK: usize = 65535 - 16;
const MAX_MESSAGE: usize = 4 * 1024 * 1024;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

pub fn decode_key(key: &str) -> Result<[u8; 32]> {
    let raw = B64.decode(key.trim()).context("not valid base64")?;
    raw.try_into().map_err(|_| anyhow::anyhow!("a key must be 32 bytes"))
}

/// New keypair as (private, public), base64 encoded.
pub fn generate_keypair() -> Result<(String, String)> {
    let kp = snow::Builder::new(NOISE_PARAMS.parse()?).generate_keypair()?;
    Ok((B64.encode(kp.private), B64.encode(kp.public)))
}

/// The public key belonging to a private key.
pub fn public_key(private: &str) -> Result<String> {
    let secret = x25519_dalek::StaticSecret::from(decode_key(private)?);
    Ok(B64.encode(x25519_dalek::PublicKey::from(&secret).as_bytes()))
}

async fn read_frame(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let len = stream.read_u16().await? as usize;
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).await?;
    Ok(buf)
}

async fn write_frame(stream: &mut TcpStream, data: &[u8]) -> std::io::Result<()> {
    let mut out = Vec::with_capacity(2 + data.len());
    out.extend_from_slice(&(data.len() as u16).to_be_bytes());
    out.extend_from_slice(data);
    stream.write_all(&out).await
}

/// An established, encrypted connection.
pub struct Channel {
    stream: TcpStream,
    noise: snow::TransportState,
}

impl Channel {
    /// Performs the handshake as initiator; `payload` (hostname etc.) travels encrypted.
    pub async fn connect<T: Serialize>(mut stream: TcpStream, private_key: &str, server_key: &str, payload: &T) -> Result<Self> {
        stream.set_nodelay(true)?;
        let private = decode_key(private_key)?;
        let server = decode_key(server_key)?;
        let mut hs = snow::Builder::new(NOISE_PARAMS.parse()?)
            .local_private_key(&private)?
            .remote_public_key(&server)?
            .prologue(PROLOGUE)?
            .build_initiator()?;
        let mut buf = vec![0u8; 65535];
        let n = hs.write_message(&serde_json::to_vec(payload)?, &mut buf)?;
        write_frame(&mut stream, &buf[..n]).await?;
        let reply = match tokio::time::timeout(HANDSHAKE_TIMEOUT, read_frame(&mut stream)).await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => bail!(
                "the server closed the connection during the handshake: hostname, agent key or server public key do \
                 not match (see the server log)"
            ),
            Ok(Err(e)) => return Err(e.into()),
            Err(_) => bail!("handshake timed out"),
        };
        hs.read_message(&reply, &mut buf).context("invalid handshake reply")?;
        Ok(Self { stream, noise: hs.into_transport_mode()? })
    }

    pub async fn send<T: Serialize>(&mut self, msg: &T) -> Result<()> {
        let body = serde_json::to_vec(msg)?;
        let mut plain = Vec::with_capacity(4 + body.len());
        plain.extend_from_slice(&(body.len() as u32).to_be_bytes());
        plain.extend_from_slice(&body);
        let mut out = vec![0u8; 65535];
        for chunk in plain.chunks(CHUNK) {
            let n = self.noise.write_message(chunk, &mut out)?;
            write_frame(&mut self.stream, &out[..n]).await?;
        }
        Ok(())
    }

    pub async fn recv<T: DeserializeOwned>(&mut self) -> Result<T> {
        let mut plain = Vec::new();
        let mut buf = vec![0u8; 65535];
        loop {
            let frame = read_frame(&mut self.stream).await?;
            let n = self.noise.read_message(&frame, &mut buf).context("decrypting message")?;
            plain.extend_from_slice(&buf[..n]);
            if plain.len() >= 4 {
                let len = u32::from_be_bytes([plain[0], plain[1], plain[2], plain[3]]) as usize;
                if len > MAX_MESSAGE {
                    bail!("message of {len} bytes exceeds the limit");
                }
                if plain.len() >= 4 + len {
                    if plain.len() > 4 + len {
                        bail!("unexpected data after message");
                    }
                    return Ok(serde_json::from_slice(&plain[4..])?);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_public_key_matches() {
        let (private, public) = generate_keypair().unwrap();
        assert_eq!(public_key(&private).unwrap(), public);
    }
}

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use mesh_core::{MeshError, NodeCard, NodeIdentity};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use x25519_dalek::{EphemeralSecret, PublicKey, StaticSecret};

/// Firewall survival ladder ordered by lowest latency / highest throughput.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportPath {
    /// Same LAN zone via mDNS discovery (~0.3 ms hop).
    LanDirect,
    /// Direct WAN encrypted QUIC / hole-punched tunnel (Iroh-style, ~20–60 ms).
    QuicP2p,
    /// Outbound-only TLS/WSS relay on Port 443 (survives strict college proxies/NAT4).
    WssRelay443,
}

impl TransportPath {
    pub fn label(self) -> &'static str {
        match self {
            Self::LanDirect => "LAN Direct (mDNS)",
            Self::QuicP2p => "WAN Direct (Iroh QUIC)",
            Self::WssRelay443 => "Port-443 WSS E2EE Relay",
        }
    }
}

/// Select the optimal transport path between two nodes based on zone & relay constraints.
pub fn select_transport_path(local: &NodeCard, remote: &NodeCard) -> TransportPath {
    if local.zone_id == remote.zone_id && remote.endpoint.is_some() && !remote.net.relay_only {
        TransportPath::LanDirect
    } else if !local.net.relay_only && !remote.net.relay_only && remote.endpoint.is_some() {
        TransportPath::QuicP2p
    } else {
        TransportPath::WssRelay443
    }
}

/// Opaque encrypted envelope relayed across WSS/443 or direct tunnels.
/// The coordinator relay sees ONLY `from_node_id`, `to_node_id`, and ciphertext.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayEnvelope {
    pub pool_id: String,
    pub from_node_id: String,
    pub to_node_id: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

/// Derive a 256-bit AEAD session key from X25519 Diffie-Hellman output via BLAKE3 KDF.
pub fn derive_session_key(my_secret: &StaticSecret, peer_public: &PublicKey, context: &str) -> [u8; 32] {
    let shared = my_secret.diffie_hellman(peer_public);
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"meshpool-e2ee-v1:");
    hasher.update(context.as_bytes());
    hasher.update(b":");
    hasher.update(shared.as_bytes());
    *hasher.finalize().as_bytes()
}

/// Convenience helper to seal an arbitrary payload into a `RelayEnvelope`.
pub fn seal_envelope(
    session_key: &[u8; 32],
    pool_id: &str,
    from_node_id: &str,
    to_node_id: &str,
    plaintext: &[u8],
) -> Result<RelayEnvelope, MeshError> {
    let cipher = Aes256Gcm::new_from_slice(session_key)
        .map_err(|e| MeshError::Crypto(format!("invalid session key: {e}")))?;
    let mut nonce_bytes = [0u8; 12];
    OsRng.fill_bytes(&mut nonce_bytes);
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext)
        .map_err(|e| MeshError::Crypto(format!("envelope encrypt: {e}")))?;

    Ok(RelayEnvelope {
        pool_id: pool_id.to_string(),
        from_node_id: from_node_id.to_string(),
        to_node_id: to_node_id.to_string(),
        nonce_b64: B64.encode(nonce_bytes),
        ciphertext_b64: B64.encode(ciphertext),
    })
}

/// Open and authenticate an encrypted `RelayEnvelope`.
pub fn open_envelope(session_key: &[u8; 32], env: &RelayEnvelope) -> Result<Vec<u8>, MeshError> {
    let nonce_bytes = B64
        .decode(&env.nonce_b64)
        .map_err(|e| MeshError::Crypto(format!("invalid nonce b64: {e}")))?;
    if nonce_bytes.len() != 12 {
        return Err(MeshError::Crypto("nonce must be 12 bytes".to_string()));
    }
    let ciphertext = B64
        .decode(&env.ciphertext_b64)
        .map_err(|e| MeshError::Crypto(format!("invalid ciphertext b64: {e}")))?;
    let cipher = Aes256Gcm::new_from_slice(session_key)
        .map_err(|e| MeshError::Crypto(format!("invalid session key: {e}")))?;
    cipher
        .decrypt(Nonce::from_slice(&nonce_bytes), ciphertext.as_ref())
        .map_err(|_| MeshError::Crypto("envelope decrypt/auth failed".to_string()))
}

/// Ephemeral tunnel handshake helper signed by each peer's Ed25519 NodeIdentity.
pub fn sign_ephemeral_key(identity: &NodeIdentity, ephemeral_pub: &PublicKey) -> String {
    identity.sign_bytes(ephemeral_pub.as_bytes())
}

pub fn generate_ephemeral_pair() -> (EphemeralSecret, PublicKey) {
    let secret = EphemeralSecret::random_from_rng(OsRng);
    let public = PublicKey::from(&secret);
    (secret, public)
}

/// Security invariant check: internal RPC endpoints (like llama.cpp rpc-server)
/// must ONLY bind to loopback (`127.0.0.1` / `localhost` / `::1`).
pub fn assert_loopback_bind(host: &str) -> Result<(), MeshError> {
    let h = host.trim().to_ascii_lowercase();
    if matches!(h.as_str(), "127.0.0.1" | "localhost" | "::1") {
        Ok(())
    } else {
        Err(MeshError::SecurityViolation(format!(
            "refusing non-loopback raw RPC bind '{host}'; bind to 127.0.0.1 and tunnel over E2EE"
        )))
    }
}

/// Signed LAN zone discovery beacon (mDNS-style payload authenticated by Ed25519).
/// Prevents spoofed LAN peers from hijacking local weight seeding or RPC routes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanBeaconPayload {
    pub node_id: String,
    pub pool_id: String,
    pub zone_id: String,
    pub listen_addr: String,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedLanBeacon {
    pub payload: LanBeaconPayload,
    pub signature_hex: String,
}

impl SignedLanBeacon {
    pub fn sign(
        identity: &NodeIdentity,
        pool_id: &str,
        zone_id: &str,
        listen_addr: &str,
        timestamp_ms: i64,
    ) -> Result<Self, MeshError> {
        let payload = LanBeaconPayload {
            node_id: identity.node_id(),
            pool_id: pool_id.to_string(),
            zone_id: zone_id.to_string(),
            listen_addr: listen_addr.to_string(),
            timestamp_ms,
        };
        let bytes = serde_json::to_vec(&payload)
            .map_err(|e| MeshError::Crypto(format!("serialize beacon: {e}")))?;
        let signature_hex = identity.sign_bytes(&bytes);
        Ok(Self { payload, signature_hex })
    }

    pub fn verify(&self, expected_pool_id: &str, now_ms: i64, max_skew_ms: i64) -> Result<(), MeshError> {
        if self.payload.pool_id != expected_pool_id {
            return Err(MeshError::SecurityViolation("LAN beacon pool_id mismatch".to_string()));
        }
        if (now_ms - self.payload.timestamp_ms).abs() > max_skew_ms {
            return Err(MeshError::SecurityViolation("LAN beacon timestamp outside allowed skew".to_string()));
        }
        let bytes = serde_json::to_vec(&self.payload)
            .map_err(|e| MeshError::Crypto(format!("serialize beacon: {e}")))?;
        NodeIdentity::verify_bytes(&self.payload.node_id, &bytes, &self.signature_hex)
    }
}

/// Framed binary E2EE helper for tunneling raw loopback RPC streams (`ggml-rpc` bridge).
pub fn seal_stream_frame(session_key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>, MeshError> {
    let cipher = Aes256Gcm::new_from_slice(session_key)
        .map_err(|e| MeshError::Crypto(format!("invalid session key: {e}")))?;
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext)
        .map_err(|e| MeshError::Crypto(format!("frame encrypt: {e}")))?;
    let total_len = (12 + ct.len()) as u32;
    let mut out = Vec::with_capacity(4 + 12 + ct.len());
    out.extend_from_slice(&total_len.to_be_bytes());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

pub fn open_stream_frame(session_key: &[u8; 32], frame: &[u8]) -> Result<Vec<u8>, MeshError> {
    if frame.len() < 4 + 12 + 16 {
        return Err(MeshError::Crypto("stream frame too short".to_string()));
    }
    let body_len = u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
    if frame.len() != 4 + body_len {
        return Err(MeshError::Crypto("stream frame length mismatch".to_string()));
    }
    let nonce = Nonce::from_slice(&frame[4..16]);
    let ct = &frame[16..];
    let cipher = Aes256Gcm::new_from_slice(session_key)
        .map_err(|e| MeshError::Crypto(format!("invalid session key: {e}")))?;
    cipher
        .decrypt(nonce, ct)
        .map_err(|_| MeshError::Crypto("stream frame decrypt/auth failed".to_string()))
}

/// Send an Ed25519-signed LAN discovery beacon over UDP to a target address (unicast or broadcast).
pub async fn send_udp_beacon(beacon: &SignedLanBeacon, target_addr: &str) -> Result<(), MeshError> {
    let sock = tokio::net::UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| MeshError::Network(format!("udp bind: {e}")))?;
    let _ = sock.set_broadcast(true);
    let bytes = serde_json::to_vec(beacon)
        .map_err(|e| MeshError::Crypto(format!("serialize beacon: {e}")))?;
    sock.send_to(&bytes, target_addr)
        .await
        .map_err(|e| MeshError::Network(format!("udp send: {e}")))?;
    Ok(())
}

/// Receive and cryptographically verify one signed LAN discovery beacon within `timeout`.
pub async fn recv_verified_udp_beacon(
    sock: &tokio::net::UdpSocket,
    expected_pool_id: &str,
    now_ms: i64,
    max_skew_ms: i64,
) -> Result<SignedLanBeacon, MeshError> {
    let mut buf = vec![0u8; 4096];
    let (n, _addr) = sock
        .recv_from(&mut buf)
        .await
        .map_err(|e| MeshError::Network(format!("udp recv: {e}")))?;
    let beacon: SignedLanBeacon = serde_json::from_slice(&buf[..n])
        .map_err(|e| MeshError::Network(format!("invalid beacon json: {e}")))?;
    beacon.verify(expected_pool_id, now_ms, max_skew_ms)?;
    Ok(beacon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn e2ee_envelope_roundtrip_and_relay_opacity() {
        let alice_sk = StaticSecret::random_from_rng(OsRng);
        let alice_pk = PublicKey::from(&alice_sk);
        let bob_sk = StaticSecret::random_from_rng(OsRng);
        let bob_pk = PublicKey::from(&bob_sk);

        let k_ab = derive_session_key(&alice_sk, &bob_pk, "pool-1");
        let k_ba = derive_session_key(&bob_sk, &alice_pk, "pool-1");
        assert_eq!(k_ab, k_ba);

        let msg = b"ggml-rpc tensor activation payload";
        let env = seal_envelope(&k_ab, "pool-1", "alice", "bob", msg).unwrap();
        assert!(!env.ciphertext_b64.contains("ggml-rpc"));

        let opened = open_envelope(&k_ba, &env).unwrap();
        assert_eq!(opened, msg);

        let wrong_key = [42u8; 32];
        assert!(open_envelope(&wrong_key, &env).is_err());
    }

    #[test]
    fn raw_rpc_bind_invariant_enforced() {
        assert!(assert_loopback_bind("127.0.0.1").is_ok());
        assert!(assert_loopback_bind("localhost").is_ok());
        assert!(assert_loopback_bind("::1").is_ok());
        assert!(assert_loopback_bind("0.0.0.0").is_err());
        assert!(assert_loopback_bind("192.168.1.5").is_err());
    }

    #[test]
    fn signed_lan_beacon_and_e2ee_stream_frame_work() {
        let id = NodeIdentity::generate();
        let beacon = SignedLanBeacon::sign(&id, "pool-lab", "lab-cs1", "10.0.0.5:9001", 1_000_000).unwrap();
        assert!(beacon.verify("pool-lab", 1_005_000, 30_000).is_ok());
        // Wrong pool rejected
        assert!(beacon.verify("other-pool", 1_005_000, 30_000).is_err());
        // Replayed / stale beacon rejected
        assert!(beacon.verify("pool-lab", 2_000_000, 30_000).is_err());

        let key = [7u8; 32];
        let payload = b"ggml-rpc-loopback-bridge-chunk";
        let frame = seal_stream_frame(&key, payload).unwrap();
        let opened = open_stream_frame(&key, &frame).unwrap();
        assert_eq!(opened, payload);

        let mut corrupt = frame.clone();
        let last = corrupt.len() - 1;
        corrupt[last] ^= 0xff;
        assert!(open_stream_frame(&key, &corrupt).is_err());
    }

    #[tokio::test]
    async fn udp_signed_lan_beacon_roundtrip() {
        let id = NodeIdentity::generate();
        let recv_sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = recv_sock.local_addr().unwrap();
        let beacon = SignedLanBeacon::sign(&id, "pool-udp", "lab-cs1", "127.0.0.1:9000", 5_000_000).unwrap();
        send_udp_beacon(&beacon, &addr.to_string()).await.unwrap();
        let got = recv_verified_udp_beacon(&recv_sock, "pool-udp", 5_001_000, 30_000).await.unwrap();
        assert_eq!(got.payload.zone_id, "lab-cs1");
        assert_eq!(got.payload.listen_addr, "127.0.0.1:9000");
    }
}

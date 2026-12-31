use chrono::{DateTime, Duration, Utc};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};

use crate::{MeshError, RunnerKind};

/// Ed25519 node identity keypair.
pub struct NodeIdentity {
    signing_key: SigningKey,
}

impl NodeIdentity {
    pub fn generate() -> Self {
        let mut csprng = OsRng;
        let signing_key = SigningKey::generate(&mut csprng);
        Self { signing_key }
    }

    pub fn from_secret_hex(hex_str: &str) -> Result<Self, MeshError> {
        let bytes = hex::decode(hex_str.trim())
            .map_err(|e| MeshError::Crypto(format!("invalid secret key hex: {e}")))?;
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| MeshError::Crypto("secret key must be 32 bytes".to_string()))?;
        Ok(Self {
            signing_key: SigningKey::from_bytes(&arr),
        })
    }

    pub fn secret_hex(&self) -> String {
        hex::encode(self.signing_key.to_bytes())
    }

    /// Public NodeId encoded as lowercase hex Ed25519 public key.
    pub fn node_id(&self) -> String {
        hex::encode(self.signing_key.verifying_key().to_bytes())
    }

    pub fn sign_bytes(&self, payload: &[u8]) -> String {
        let sig: Signature = self.signing_key.sign(payload);
        hex::encode(sig.to_bytes())
    }

    pub fn verify_bytes(node_id_hex: &str, payload: &[u8], sig_hex: &str) -> Result<(), MeshError> {
        let pk_bytes = hex::decode(node_id_hex.trim())
            .map_err(|e| MeshError::Crypto(format!("invalid node_id hex: {e}")))?;
        let pk_arr: [u8; 32] = pk_bytes
            .try_into()
            .map_err(|_| MeshError::Crypto("node_id must be 32 bytes".to_string()))?;
        let vk = VerifyingKey::from_bytes(&pk_arr)
            .map_err(|e| MeshError::Crypto(format!("invalid Ed25519 public key: {e}")))?;

        let sig_bytes = hex::decode(sig_hex.trim())
            .map_err(|e| MeshError::Crypto(format!("invalid signature hex: {e}")))?;
        let sig_arr: [u8; 64] = sig_bytes
            .try_into()
            .map_err(|_| MeshError::Crypto("signature must be 64 bytes".to_string()))?;
        let sig = Signature::from_bytes(&sig_arr);

        vk.verify(payload, &sig)
            .map_err(|_| MeshError::Crypto("signature verification failed".to_string()))
    }
}

/// Short-lived Ed25519-signed capability token scoped to a single task lease.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityClaims {
    pub token_id: String,
    pub task_id: String,
    pub job_id: String,
    pub pool_id: String,
    pub node_id: String,
    pub runner: RunnerKind,
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub max_cpu_pct: u8,
    pub max_ram_mb: u64,
    pub max_runtime_s: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedCapabilityToken {
    pub claims: CapabilityClaims,
    pub issuer_node_id: String,
    pub signature_hex: String,
}

impl SignedCapabilityToken {
    pub fn issue(
        issuer: &NodeIdentity,
        task_id: String,
        job_id: String,
        pool_id: String,
        node_id: String,
        runner: RunnerKind,
        ttl_seconds: i64,
        max_cpu_pct: u8,
        max_ram_mb: u64,
        max_runtime_s: u64,
    ) -> Result<Self, MeshError> {
        let now = Utc::now();
        let claims = CapabilityClaims {
            token_id: uuid::Uuid::new_v4().to_string(),
            task_id,
            job_id,
            pool_id,
            node_id,
            runner,
            issued_at: now,
            expires_at: now + Duration::seconds(ttl_seconds),
            max_cpu_pct,
            max_ram_mb,
            max_runtime_s,
        };
        let canonical = serde_json::to_vec(&claims)
            .map_err(|e| MeshError::Crypto(format!("serialize claims: {e}")))?;
        let signature_hex = issuer.sign_bytes(&canonical);
        Ok(Self {
            claims,
            issuer_node_id: issuer.node_id(),
            signature_hex,
        })
    }

    pub fn encode(&self) -> Result<String, MeshError> {
        serde_json::to_string(self).map_err(|e| MeshError::Crypto(format!("encode token: {e}")))
    }

    pub fn decode(raw: &str) -> Result<Self, MeshError> {
        serde_json::from_str(raw).map_err(|e| MeshError::InvalidToken(format!("malformed token: {e}")))
    }

    /// Verify signature, expiration, target node, and runner match.
    pub fn verify_for(
        &self,
        expected_node_id: &str,
        expected_runner: RunnerKind,
        expected_issuer: Option<&str>,
    ) -> Result<(), MeshError> {
        if let Some(issuer) = expected_issuer {
            if self.issuer_node_id != issuer {
                return Err(MeshError::InvalidToken("unexpected token issuer".to_string()));
            }
        }
        if self.claims.node_id != expected_node_id {
            return Err(MeshError::InvalidToken("token node_id mismatch".to_string()));
        }
        if self.claims.runner != expected_runner {
            return Err(MeshError::InvalidToken("token runner mismatch".to_string()));
        }
        if Utc::now() > self.claims.expires_at {
            return Err(MeshError::InvalidToken("token expired".to_string()));
        }
        let canonical = serde_json::to_vec(&self.claims)
            .map_err(|e| MeshError::InvalidToken(format!("serialize claims: {e}")))?;
        NodeIdentity::verify_bytes(&self.issuer_node_id, &canonical, &self.signature_hex)
            .map_err(|e| MeshError::InvalidToken(e.to_string()))
    }
}

/// Deterministic privacy-preserving IP hash (salted BLAKE3 truncated).
pub fn hash_public_ip(ip: &str, salt: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(salt.as_bytes());
    hasher.update(b":");
    hasher.update(ip.as_bytes());
    hasher.finalize().to_hex()[..16].to_string()
}

/// Short human-friendly invite code (e.g., `MESH-7K9P-2Q4W`).
pub fn generate_invite_code() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut bytes = [0u8; 8];
    rand::RngCore::fill_bytes(&mut OsRng, &mut bytes);
    let part1: String = bytes[..4]
        .iter()
        .map(|b| ALPHABET[(*b as usize) % ALPHABET.len()] as char)
        .collect();
    let part2: String = bytes[4..]
        .iter()
        .map(|b| ALPHABET[(*b as usize) % ALPHABET.len()] as char)
        .collect();
    format!("MESH-{part1}-{part2}")
}

/// TOPLOC-style compact activation verification proof for untrusted inference nodes.
/// Commits to the top-`k` largest magnitude activation indices + quantized values + BLAKE3 hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivationProof {
    pub layer_index: u32,
    pub token_index: u32,
    /// Pairs of `(tensor_index, quantized_i16_value)` sorted by descending magnitude.
    pub top_k: Vec<(u32, i16)>,
    pub proof_blake3: String,
}

impl ActivationProof {
    pub fn compute(layer_index: u32, token_index: u32, activations: &[f32], k: usize) -> Self {
        let mut indexed: Vec<(usize, f32)> = activations.iter().copied().enumerate().collect();
        indexed.sort_by(|a, b| {
            b.1.abs()
                .partial_cmp(&a.1.abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let top_k: Vec<(u32, i16)> = indexed
            .into_iter()
            .take(k.min(activations.len()))
            .map(|(i, v)| (i as u32, (v.clamp(-32.0, 32.0) * 1000.0).round() as i16))
            .collect();
        let mut hasher = blake3::Hasher::new();
        hasher.update(&layer_index.to_le_bytes());
        hasher.update(&token_index.to_le_bytes());
        for (idx, qv) in &top_k {
            hasher.update(&idx.to_le_bytes());
            hasher.update(&qv.to_le_bytes());
        }
        Self {
            layer_index,
            token_index,
            top_k,
            proof_blake3: hasher.finalize().to_hex().to_string(),
        }
    }

    /// Verify both integrity hash and tolerance match against an expected activation slice.
    pub fn verify_against(&self, expected: &[f32], tolerance_q: i16) -> bool {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&self.layer_index.to_le_bytes());
        hasher.update(&self.token_index.to_le_bytes());
        for (idx, qv) in &self.top_k {
            hasher.update(&idx.to_le_bytes());
            hasher.update(&qv.to_le_bytes());
        }
        if hasher.finalize().to_hex().to_string() != self.proof_blake3 {
            return false;
        }
        self.top_k.iter().all(|&(idx, qv)| {
            let Some(&val) = expected.get(idx as usize) else {
                return false;
            };
            let eqv = (val.clamp(-32.0, 32.0) * 1000.0).round() as i16;
            (eqv - qv).abs() <= tolerance_q
        })
    }
}

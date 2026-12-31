use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use mesh_core::{BlobManifest, ErasureConfig, MeshError, NodeCard};
use rand::rngs::OsRng;
use rand::RngCore;
use reed_solomon_erasure::galois_8::ReedSolomon;

pub const DEFAULT_CHUNK_SIZE: usize = 4 * 1024 * 1024; // 4 MiB

/// Content-addressed BLAKE3 chunk store with deduplication and LAN-first peer selection.
#[derive(Clone)]
pub struct BlobStore {
    root: PathBuf,
    chunk_size: usize,
    quota_bytes: u64,
}

impl BlobStore {
    pub fn open(root: impl Into<PathBuf>, chunk_size: usize, quota_mb: u64) -> Result<Self, MeshError> {
        let root = root.into();
        fs::create_dir_all(root.join("chunks"))
            .map_err(|e| MeshError::Storage(format!("create chunk dir: {e}")))?;
        fs::create_dir_all(root.join("manifests"))
            .map_err(|e| MeshError::Storage(format!("create manifest dir: {e}")))?;
        Ok(Self {
            root,
            chunk_size: chunk_size.max(1024),
            quota_bytes: quota_mb.saturating_mul(1024 * 1024),
        })
    }

    fn chunk_path(&self, hash_hex: &str) -> PathBuf {
        let prefix = &hash_hex[..hash_hex.len().min(2)];
        self.root.join("chunks").join(prefix).join(hash_hex)
    }

    pub fn put_chunk(&self, data: &[u8]) -> Result<String, MeshError> {
        let hash = blake3::hash(data).to_hex().to_string();
        let path = self.chunk_path(&hash);
        if !path.exists() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| MeshError::Storage(format!("create chunk bucket: {e}")))?;
            }
            fs::write(&path, data)
                .map_err(|e| MeshError::Storage(format!("write chunk {hash}: {e}")))?;
        }
        Ok(hash)
    }

    pub fn get_chunk(&self, hash_hex: &str) -> Result<Vec<u8>, MeshError> {
        let path = self.chunk_path(hash_hex);
        let data = fs::read(&path)
            .map_err(|e| MeshError::NotFound(format!("chunk {hash_hex} not found: {e}")))?;
        let actual = blake3::hash(&data).to_hex().to_string();
        if actual != hash_hex {
            return Err(MeshError::SecurityViolation(format!(
                "BLAKE3 integrity check failed for chunk {hash_hex}"
            )));
        }
        Ok(data)
    }

    pub fn has_chunk(&self, hash_hex: &str) -> bool {
        self.chunk_path(hash_hex).is_file()
    }

    /// Store arbitrary bytes as deduplicated BLAKE3 chunks and emit a manifest.
    pub fn put_bytes(&self, data: &[u8], owner_node_id: &str) -> Result<BlobManifest, MeshError> {
        let root_blake3 = blake3::hash(data).to_hex().to_string();
        let mut chunk_hashes = Vec::new();
        let mut chunk_holders = BTreeMap::new();

        for slice in data.chunks(self.chunk_size) {
            let h = self.put_chunk(slice)?;
            chunk_holders
                .entry(h.clone())
                .or_insert_with(|| vec![owner_node_id.to_string()]);
            chunk_hashes.push(h);
        }
        if data.is_empty() {
            let h = self.put_chunk(&[])?;
            chunk_holders.insert(h.clone(), vec![owner_node_id.to_string()]);
            chunk_hashes.push(h);
        }

        let manifest = BlobManifest {
            root_blake3: root_blake3.clone(),
            total_bytes: data.len() as u64,
            chunk_size: self.chunk_size,
            encrypted: false,
            erasure: None,
            chunk_hashes,
            chunk_holders,
        };
        let manifest_path = self.root.join("manifests").join(format!("{root_blake3}.json"));
        let json = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| MeshError::Storage(format!("serialize manifest: {e}")))?;
        fs::write(manifest_path, json)
            .map_err(|e| MeshError::Storage(format!("write manifest: {e}")))?;
        Ok(manifest)
    }

    pub fn get_bytes(&self, manifest: &BlobManifest) -> Result<Vec<u8>, MeshError> {
        let mut out = Vec::with_capacity(manifest.total_bytes as usize);
        for h in &manifest.chunk_hashes {
            out.extend_from_slice(&self.get_chunk(h)?);
        }
        let actual = blake3::hash(&out).to_hex().to_string();
        if actual != manifest.root_blake3 {
            return Err(MeshError::SecurityViolation(
                "reassembled blob root BLAKE3 mismatch".to_string(),
            ));
        }
        Ok(out)
    }

    pub fn total_bytes_on_disk(&self) -> u64 {
        fn dir_size(p: &Path) -> u64 {
            let Ok(entries) = fs::read_dir(p) else {
                return 0;
            };
            entries
                .flatten()
                .map(|e| {
                    let path = e.path();
                    if path.is_dir() {
                        dir_size(&path)
                    } else {
                        e.metadata().map(|m| m.len()).unwrap_or(0)
                    }
                })
                .sum()
        }
        dir_size(&self.root.join("chunks"))
    }

    pub fn quota_bytes(&self) -> u64 {
        self.quota_bytes
    }

    /// Evict oldest cached chunks (LRU by file mtime) until disk usage is within `quota_bytes`.
    /// Returns `(evicted_count, bytes_freed)`.
    pub fn evict_lru_to_quota(&self) -> Result<(usize, u64), MeshError> {
        let mut entries: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
        fn collect(dir: &Path, out: &mut Vec<(PathBuf, u64, std::time::SystemTime)>) {
            let Ok(rd) = fs::read_dir(dir) else { return };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    collect(&p, out);
                } else if let Ok(meta) = e.metadata() {
                    let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                    out.push((p, meta.len(), mtime));
                }
            }
        }
        collect(&self.root.join("chunks"), &mut entries);
        let mut total: u64 = entries.iter().map(|(_, sz, _)| *sz).sum();
        if total <= self.quota_bytes {
            return Ok((0, 0));
        }
        // Oldest first
        entries.sort_by_key(|(_, _, mt)| *mt);
        let mut evicted = 0usize;
        let mut freed = 0u64;
        for (path, sz, _) in entries {
            if total <= self.quota_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(sz);
                freed = freed.saturating_add(sz);
                evicted += 1;
            }
        }
        Ok((evicted, freed))
    }
}

/// Choose the best peer to fetch a chunk from: same LAN zone first, then fastest online node.
pub fn select_lan_first_holder<'a>(
    my_zone: &str,
    holder_ids: &[String],
    nodes: &'a [NodeCard],
) -> Option<&'a NodeCard> {
    let mut candidates: Vec<&NodeCard> = nodes
        .iter()
        .filter(|n| {
            holder_ids.contains(&n.node_id)
                && matches!(n.status, mesh_core::NodeStatus::Online | mesh_core::NodeStatus::Busy)
        })
        .collect();

    candidates.sort_by(|a, b| {
        let a_local = a.zone_id == my_zone;
        let b_local = b.zone_id == my_zone;
        b_local.cmp(&a_local).then_with(|| {
            b.net
                .up_mbps
                .partial_cmp(&a.net.up_mbps)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    candidates.into_iter().next()
}

/// Client-side encrypted vault shard bundle (AES-256-GCM + Reed-Solomon k-of-n).
#[derive(Debug, Clone)]
pub struct VaultShards {
    pub nonce: [u8; 12],
    pub original_ciphertext_len: usize,
    pub erasure: ErasureConfig,
    pub shards: Vec<Vec<u8>>,
}

/// Encrypt plaintext client-side with AES-256-GCM before erasure coding into `k + parity = n` shards.
pub fn vault_encrypt_and_shard(
    key: &[u8; 32],
    plaintext: &[u8],
    data_shards: usize,
    parity_shards: usize,
) -> Result<VaultShards, MeshError> {
    if data_shards == 0 || parity_shards == 0 {
        return Err(MeshError::InvalidInput("data_shards and parity_shards must be > 0".to_string()));
    }
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|e| MeshError::Crypto(format!("invalid AES-256 key: {e}")))?;
    let mut nonce_bytes = [0u8; 12];
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);

    let ciphertext = cipher
        .encrypt(nonce, plaintext)
        .map_err(|e| MeshError::Crypto(format!("AES-256-GCM encrypt failed: {e}")))?;

    let original_ciphertext_len = ciphertext.len();
    let shard_len = (original_ciphertext_len + data_shards - 1) / data_shards;
    let total_shards = data_shards + parity_shards;
    let mut shards: Vec<Vec<u8>> = vec![vec![0u8; shard_len]; total_shards];
    for (i, chunk) in ciphertext.chunks(shard_len).enumerate() {
        shards[i][..chunk.len()].copy_from_slice(chunk);
    }

    let rs = ReedSolomon::new(data_shards, parity_shards)
        .map_err(|e| MeshError::Crypto(format!("reed-solomon init: {e}")))?;
    rs.encode(&mut shards)
        .map_err(|e| MeshError::Crypto(format!("reed-solomon encode: {e}")))?;

    Ok(VaultShards {
        nonce: nonce_bytes,
        original_ciphertext_len,
        erasure: ErasureConfig {
            k: data_shards,
            n: total_shards,
        },
        shards,
    })
}

/// Reconstruct and decrypt a client-side vault object from any `k` surviving shards.
pub fn vault_reconstruct_and_decrypt(
    key: &[u8; 32],
    nonce_bytes: &[u8; 12],
    original_ciphertext_len: usize,
    erasure: &ErasureConfig,
    mut maybe_shards: Vec<Option<Vec<u8>>>,
) -> Result<Vec<u8>, MeshError> {
    let parity = erasure.n.saturating_sub(erasure.k);
    let rs = ReedSolomon::new(erasure.k, parity)
        .map_err(|e| MeshError::Crypto(format!("reed-solomon init: {e}")))?;
    rs.reconstruct(&mut maybe_shards)
        .map_err(|e| MeshError::Storage(format!("insufficient shards to reconstruct: {e}")))?;

    let mut ciphertext = Vec::with_capacity(original_ciphertext_len);
    for shard in maybe_shards.into_iter().take(erasure.k) {
        let s = shard.ok_or_else(|| MeshError::Storage("missing reconstructed data shard".to_string()))?;
        ciphertext.extend_from_slice(&s);
    }
    ciphertext.truncate(original_ciphertext_len);

    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|e| MeshError::Crypto(format!("invalid AES-256 key: {e}")))?;
    cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ciphertext.as_ref())
        .map_err(|_| MeshError::Crypto("AES-256-GCM decrypt failed (wrong key or corrupted data)".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blob_store_roundtrip_and_dedup() {
        let dir = std::env::temp_dir().join(format!("meshpool_blob_test_{}", rand::random::<u64>()));
        let store = BlobStore::open(&dir, 1024, 64).unwrap();
        let data = b"hello meshpool blake3 chunk store!".repeat(100);
        let m1 = store.put_bytes(&data, "node-a").unwrap();
        let m2 = store.put_bytes(&data, "node-b").unwrap();
        assert_eq!(m1.root_blake3, m2.root_blake3);
        let recovered = store.get_bytes(&m1).unwrap();
        assert_eq!(recovered, data);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn vault_survives_missing_shards() {
        let mut key = [0u8; 32];
        OsRng.fill_bytes(&mut key);
        let secret = b"Private research notes encrypted before leaving owner laptop!";
        let bundle = vault_encrypt_and_shard(&key, secret, 3, 2).unwrap();
        assert_eq!(bundle.shards.len(), 5);

        // Simulate 2 laptops offline (drop shards 0 and 4).
        let mut surviving: Vec<Option<Vec<u8>>> = bundle.shards.into_iter().map(Some).collect();
        surviving[0] = None;
        surviving[4] = None;

        let recovered = vault_reconstruct_and_decrypt(
            &key,
            &bundle.nonce,
            bundle.original_ciphertext_len,
            &bundle.erasure,
            surviving,
        )
        .unwrap();
        assert_eq!(recovered, secret);
    }

    #[test]
    fn lru_eviction_enforces_ssd_quota() {
        let dir = std::env::temp_dir().join(format!("meshpool_lru_test_{}", rand::random::<u64>()));
        // Tiny 2 KB quota
        let store = BlobStore::open(&dir, 1024, 0).unwrap();
        let store = BlobStore {
            root: store.root,
            chunk_size: store.chunk_size,
            quota_bytes: 2048,
        };
        store.put_chunk(&vec![1u8; 1024]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        store.put_chunk(&vec![2u8; 1024]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let newest = store.put_chunk(&vec![3u8; 1024]).unwrap();
        assert!(store.total_bytes_on_disk() >= 3072);

        let (evicted, freed) = store.evict_lru_to_quota().unwrap();
        assert!(evicted >= 1);
        assert!(freed >= 1024);
        assert!(store.total_bytes_on_disk() <= 2048);
        assert!(store.has_chunk(&newest));
        let _ = fs::remove_dir_all(&dir);
    }
}

//! Native (`#[cfg(not(target_arch = "wasm32"))]`) background HTTP/HTTPS pack
//! loader powered by pure-Rust `ureq` (`rustls-no-provider` + `rustls-webpki-roots`)
//! + `rustls-rustcrypto` and a local content-addressed disk CAS cache.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::Agent;

use crate::error::StreamError;
use crate::manifest::{AssetCodec, PackManifest};
use crate::mount::{DecodedAsset, MountedPack, PendingMountQueue};
use crate::security::{verify_and_decode_blob, verify_sha256};

/// Content-addressed local disk cache storing verified wire blobs under `<root>/blobs/<sha256>`.
#[derive(Clone, Debug)]
pub struct CasDiskCache {
    root: PathBuf,
}

impl CasDiskCache {
    /// Opens or creates a CAS disk cache rooted at `root`.
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, StreamError> {
        let root = root.into();
        fs::create_dir_all(root.join("blobs"))
            .map_err(|e| StreamError::Io(format!("create CAS dir {}: {e}", root.display())))?;
        Ok(Self { root })
    }

    /// Root directory of this CAS cache.
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn blob_path(&self, sha256: &str) -> Result<PathBuf, StreamError> {
        let lower = sha256.to_ascii_lowercase();
        if lower.len() != 64 || !lower.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(StreamError::InvalidPath(format!(
                "invalid SHA-256 cache key: {sha256:?}"
            )));
        }
        Ok(self.root.join("blobs").join(lower))
    }

    /// Reads a blob from the local CAS cache and verifies its SHA-256 digest.
    /// Returns `Ok(None)` on cache miss (or corrupt local entry, which is ignored).
    pub fn get_verified(&self, sha256: &str) -> Result<Option<Vec<u8>>, StreamError> {
        let path = self.blob_path(sha256)?;
        if !path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&path)
            .map_err(|e| StreamError::Io(format!("read CAS blob {}: {e}", path.display())))?;
        if verify_sha256(&bytes, sha256).is_ok() {
            Ok(Some(bytes))
        } else {
            // Silently treat corrupted cache file as a cache miss so fresh network fetch recovers.
            let _ = fs::remove_file(&path);
            Ok(None)
        }
    }

    /// Stores a SHA-256-verified wire blob atomically into `<root>/blobs/<sha256>`.
    pub fn put_verified(&self, sha256: &str, bytes: &[u8]) -> Result<(), StreamError> {
        verify_sha256(bytes, sha256)?;
        let path = self.blob_path(sha256)?;
        let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
        fs::write(&tmp, bytes)
            .map_err(|e| StreamError::Io(format!("write CAS temp {}: {e}", tmp.display())))?;
        fs::rename(&tmp, &path)
            .map_err(|e| StreamError::Io(format!("commit CAS blob {}: {e}", path.display())))?;
        Ok(())
    }
}

/// Statistics for one streaming fetch/decode pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FetchStats {
    pub blobs_from_cache: usize,
    pub blobs_from_http: usize,
    pub wire_bytes_fetched: usize,
    pub decoded_bytes_total: usize,
}

/// Pure-Rust native HTTP/HTTPS streaming pack loader (`ureq` + `rustls-rustcrypto`).
#[derive(Clone)]
pub struct NativePackLoader {
    agent: Agent,
    cache: Option<CasDiskCache>,
    max_wire_blob_bytes: usize,
}

impl NativePackLoader {
    /// Builds a loader configured with pure-Rust `rustls-rustcrypto` TLS (zero C/C++ crypto).
    pub fn new(cache: Option<CasDiskCache>) -> Self {
        let crypto_provider = Arc::new(rustls_rustcrypto::provider());
        let tls_config = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::WebPki)
            .unversioned_rustls_crypto_provider(crypto_provider)
            .build();
        let agent = Agent::config_builder()
            .tls_config(tls_config)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .new_agent();

        Self {
            agent,
            cache,
            max_wire_blob_bytes: 32 * 1024 * 1024,
        }
    }

    /// Configures maximum wire bytes allowed for a single HTTP response body.
    pub fn with_max_wire_blob_bytes(mut self, max_bytes: usize) -> Self {
        self.max_wire_blob_bytes = max_bytes;
        self
    }

    /// Performs a bounded HTTP/HTTPS GET request via `ureq` + `rustls-rustcrypto`.
    pub fn http_get_bytes(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, StreamError> {
        let mut resp = self
            .agent
            .get(url)
            .call()
            .map_err(|e| StreamError::Http(format!("GET {url}: {e}")))?;
        let mut reader = resp
            .body_mut()
            .as_reader()
            .take(max_bytes.saturating_add(1) as u64);
        let mut buf = Vec::new();
        reader
            .read_to_end(&mut buf)
            .map_err(|e| StreamError::Http(format!("read body {url}: {e}")))?;
        if buf.len() > max_bytes {
            return Err(StreamError::DecompressCapExceeded {
                cap: max_bytes,
                read_bytes: buf.len(),
            });
        }
        Ok(buf)
    }

    /// Fetches `<base_url>/pack.json`, verifies its root digest, loads all referenced
    /// blobs (preferring local [`CasDiskCache`] before HTTP), runs all 4 security
    /// guards + pure-Rust decoding, and returns a mount-ready [`MountedPack`].
    pub fn fetch_and_decode_pack(
        &self,
        base_url: &str,
    ) -> Result<(Arc<MountedPack>, FetchStats), StreamError> {
        let base = base_url.trim_end_matches('/');
        let manifest_bytes = self.http_get_bytes(&format!("{base}/pack.json"), 2 * 1024 * 1024)?;
        let manifest = PackManifest::from_json_bytes(&manifest_bytes)?;

        let mut stats = FetchStats::default();
        let mut assets = HashMap::with_capacity(manifest.entries.len());
        let mut lua_scripts = HashMap::new();

        for entry in &manifest.entries {
            let wire_bytes = if let Some(cache) = &self.cache {
                if let Some(hit) = cache.get_verified(&entry.sha256)? {
                    stats.blobs_from_cache += 1;
                    hit
                } else {
                    let blob_url = format!("{base}/blobs/{}", entry.sha256.to_ascii_lowercase());
                    let fetched = self.http_get_bytes(
                        &blob_url,
                        self.max_wire_blob_bytes
                            .min(entry.compressed_bytes.saturating_add(64 * 1024)),
                    )?;
                    stats.blobs_from_http += 1;
                    stats.wire_bytes_fetched += fetched.len();
                    cache.put_verified(&entry.sha256, &fetched)?;
                    fetched
                }
            } else {
                let blob_url = format!("{base}/blobs/{}", entry.sha256.to_ascii_lowercase());
                let fetched = self.http_get_bytes(
                    &blob_url,
                    self.max_wire_blob_bytes
                        .min(entry.compressed_bytes.saturating_add(64 * 1024)),
                )?;
                stats.blobs_from_http += 1;
                stats.wire_bytes_fetched += fetched.len();
                fetched
            };

            let (norm_path, decoded) = verify_and_decode_blob(entry, &wire_bytes)?;
            stats.decoded_bytes_total += decoded.len();

            if entry.codec == AssetCodec::Lua {
                let script = String::from_utf8(decoded.clone())
                    .map_err(|e| StreamError::Codec(format!("Lua UTF-8 error: {e}")))?;
                lua_scripts.insert(norm_path.clone(), script);
            }

            assets.insert(
                norm_path.clone(),
                Arc::new(DecodedAsset {
                    logical_path: norm_path,
                    codec: entry.codec,
                    sha256: entry.sha256.to_ascii_lowercase(),
                    bytes: decoded,
                }),
            );
        }

        let pack = Arc::new(MountedPack {
            pack_id: manifest.pack_id,
            schema_version: manifest.schema_version,
            manifest_root_sha256: manifest.manifest_root_sha256,
            dependencies: manifest.dependencies,
            assets,
            lua_scripts,
        });
        Ok((pack, stats))
    }

    /// Loads, verifies (all 4 security guards), and decodes a content-addressed pack
    /// from a local directory (`<dir>/pack.json` + `<dir>/blobs/<sha256>`).
    pub fn load_pack_from_dir(dir: &Path) -> Result<(Arc<MountedPack>, FetchStats), StreamError> {
        let manifest_path = if dir.is_file() {
            dir.to_path_buf()
        } else {
            dir.join("pack.json")
        };
        let pack_root = manifest_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let manifest_bytes = fs::read(&manifest_path)
            .map_err(|e| StreamError::Io(format!("read {}: {e}", manifest_path.display())))?;
        let manifest = PackManifest::from_json_bytes(&manifest_bytes)?;

        let mut stats = FetchStats::default();
        let mut assets = HashMap::with_capacity(manifest.entries.len());
        let mut lua_scripts = HashMap::new();

        for entry in &manifest.entries {
            let sha = entry.sha256.to_ascii_lowercase();
            let blob_path = pack_root.join("blobs").join(&sha);
            let wire_bytes = fs::read(&blob_path)
                .map_err(|e| StreamError::Io(format!("read {}: {e}", blob_path.display())))?;
            stats.blobs_from_cache += 1;
            let (norm_path, decoded) = verify_and_decode_blob(entry, &wire_bytes)?;
            stats.decoded_bytes_total += decoded.len();

            if entry.codec == AssetCodec::Lua {
                let script = String::from_utf8(decoded.clone())
                    .map_err(|e| StreamError::Codec(format!("Lua UTF-8 error: {e}")))?;
                lua_scripts.insert(norm_path.clone(), script);
            }
            assets.insert(
                norm_path.clone(),
                Arc::new(DecodedAsset {
                    logical_path: norm_path,
                    codec: entry.codec,
                    sha256: sha,
                    bytes: decoded,
                }),
            );
        }

        let pack = Arc::new(MountedPack {
            pack_id: manifest.pack_id,
            schema_version: manifest.schema_version,
            manifest_root_sha256: manifest.manifest_root_sha256,
            dependencies: manifest.dependencies,
            assets,
            lua_scripts,
        });
        Ok((pack, stats))
    }

    /// Spawns a background worker thread to stream, verify, decode, and enqueue
    /// a remote HTTP(S) pack OR local pack directory into `queue` so the main
    /// simulation loop mounts it on the next tick boundary with zero dropped frames.
    pub fn spawn_fetch_pack(
        &self,
        url_or_path: impl Into<String>,
        queue: Arc<PendingMountQueue>,
    ) -> thread::JoinHandle<Result<FetchStats, StreamError>> {
        let loader = self.clone();
        let src = url_or_path.into();
        thread::spawn(move || {
            let is_http = src.starts_with("http://") || src.starts_with("https://");
            let (pack, stats) = if is_http {
                let base = src.trim_end_matches("/pack.json");
                loader.fetch_and_decode_pack(base)?
            } else {
                Self::load_pack_from_dir(Path::new(&src))?
            };
            queue.enqueue(pack);
            Ok(stats)
        })
    }
}

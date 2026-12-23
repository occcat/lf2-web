//! Content-addressed `pack.json` manifest schema, canonical root SHA-256
//! computation, and serialization helpers.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::StreamError;
use crate::security::sanitize_vfs_path;

/// Current supported `pack.json` schema version.
pub const PACK_SCHEMA_VERSION: u32 = 1;

/// Wire encoding of an individual blob inside a content-addressed character/asset pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AssetCodec {
    /// Uncompressed raw bytes.
    #[serde(rename = "raw")]
    Raw,
    /// Pure Zstd frame.
    #[serde(rename = "zstd")]
    Zstd,
    /// Zstd-compressed BMP sprite sheet.
    #[serde(rename = "zstd-bmp")]
    ZstdBmp,
    /// 1st-order Delta-PCM WAV wrapped in a Zstd frame.
    #[serde(rename = "dpcm-zstd-wav")]
    DpcmZstdWav,
    /// Plaintext (pre-decrypted) LF2 `.dat` wrapped in a Zstd frame.
    #[serde(rename = "plain-zstd-dat")]
    PlainZstdDat,
    /// RFC 1950 Zlib stream (pure-Rust `flate2`).
    #[serde(rename = "zlib")]
    Zlib,
    /// Untrusted Lua script (raw UTF-8 or Zstd-compressed if Zstd magic present).
    #[serde(rename = "lua")]
    Lua,
}

impl AssetCodec {
    /// Canonical lowercase wire tag used in `manifest_root_sha256` hashing.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Zstd => "zstd",
            Self::ZstdBmp => "zstd-bmp",
            Self::DpcmZstdWav => "dpcm-zstd-wav",
            Self::PlainZstdDat => "plain-zstd-dat",
            Self::Zlib => "zlib",
            Self::Lua => "lua",
        }
    }
}

/// One content-addressed asset entry declared inside [`PackManifest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackEntry {
    /// Relative lowercase POSIX VFS path (e.g. `"data/shadow.dat"`).
    pub logical_path: String,
    /// Lowercase 64-hex-character SHA-256 of the compressed blob on the wire.
    pub sha256: String,
    /// Wire encoding used to decode this blob.
    pub codec: AssetCodec,
    /// Expected compressed byte length on the wire.
    pub compressed_bytes: usize,
    /// Strict anti-zip-bomb upper bound on decompressed output bytes.
    pub raw_bytes_cap: usize,
}

/// Content-addressed `pack.json` manifest describing a remote character, stage,
/// or resource bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackManifest {
    pub pack_id: String,
    pub schema_version: u32,
    pub manifest_root_sha256: String,
    #[serde(default)]
    pub dependencies: Vec<String>,
    pub entries: Vec<PackEntry>,
}

impl PackManifest {
    /// Constructs a new manifest and automatically populates `manifest_root_sha256`.
    pub fn new(
        pack_id: impl Into<String>,
        dependencies: Vec<String>,
        entries: Vec<PackEntry>,
    ) -> Self {
        let mut manifest = Self {
            pack_id: pack_id.into(),
            schema_version: PACK_SCHEMA_VERSION,
            manifest_root_sha256: String::new(),
            dependencies,
            entries,
        };
        manifest.manifest_root_sha256 = manifest.compute_root_sha256();
        manifest
    }

    /// Computes the deterministic SHA-256 root digest over `(schema_version,
    /// pack_id, sorted dependencies, sorted entries)` for instant multiplayer
    /// and replay content-integrity handshakes.
    pub fn compute_root_sha256(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"lf2.pack.v");
        h.update(self.schema_version.to_string().as_bytes());
        h.update(b"\n");
        h.update(self.pack_id.as_bytes());
        h.update(b"\n");

        let mut deps = self.dependencies.clone();
        deps.sort();
        for dep in &deps {
            h.update(b"dep:");
            h.update(dep.as_bytes());
            h.update(b"\n");
        }

        let mut sorted_entries: Vec<&PackEntry> = self.entries.iter().collect();
        sorted_entries.sort_by(|a, b| a.logical_path.cmp(&b.logical_path));
        for e in sorted_entries {
            h.update(e.logical_path.as_bytes());
            h.update(b"|");
            h.update(e.sha256.to_ascii_lowercase().as_bytes());
            h.update(b"|");
            h.update(e.codec.as_str().as_bytes());
            h.update(b"|");
            h.update(e.compressed_bytes.to_string().as_bytes());
            h.update(b"|");
            h.update(e.raw_bytes_cap.to_string().as_bytes());
            h.update(b"\n");
        }
        hex::encode(h.finalize())
    }

    /// Validates `schema_version`, `manifest_root_sha256`, and all entry VFS paths.
    pub fn validate(&self) -> Result<(), StreamError> {
        if self.schema_version != PACK_SCHEMA_VERSION {
            return Err(StreamError::UnsupportedSchemaVersion(self.schema_version));
        }
        let actual = self.compute_root_sha256();
        if actual != self.manifest_root_sha256.to_ascii_lowercase() {
            return Err(StreamError::ManifestRootMismatch {
                expected: self.manifest_root_sha256.clone(),
                actual,
            });
        }
        for e in &self.entries {
            let _ = sanitize_vfs_path(&e.logical_path)?;
        }
        Ok(())
    }

    /// Parses and validates a `pack.json` byte slice.
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, StreamError> {
        let manifest: Self =
            serde_json::from_slice(bytes).map_err(|e| StreamError::Json(e.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Serializes this manifest to pretty-printed UTF-8 JSON bytes.
    pub fn to_json_pretty(&self) -> Result<Vec<u8>, StreamError> {
        serde_json::to_vec_pretty(self).map_err(|e| StreamError::Json(e.to_string()))
    }
}

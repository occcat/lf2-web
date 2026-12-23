//! Staging & four-layer verified pack assembly bridging `lf2-stream` into [`crate::Lf2App`].

use std::collections::HashMap;
use std::sync::Arc;

use lf2_stream::{
    verify_and_decode_blob, AssetCodec, DecodedAsset, MountedPack, PackManifest, StreamError,
};

/// Transactional staging session for progressive pack delivery (used by the
/// 3-step Wasm ABI `lf2_web_pack_{begin,push_blob,commit}` and direct host tests).
///
/// No asset ever touches the live VFS, `AssetDb`, `Renderer`, `AudioMixer`, or
/// `LuaSandbox` until EVERY blob passes SHA-256, anti-zip-bomb, path sanitization,
/// and untrusted Lua sandbox validation and `commit()` succeeds.
#[derive(Debug)]
pub struct PackStagingSession {
    manifest: PackManifest,
    assets: HashMap<String, Arc<DecodedAsset>>,
    lua_scripts: HashMap<String, String>,
}

impl PackStagingSession {
    /// Starts a new staging session after validating `pack.json` schema, canonical
    /// `manifest_root_sha256`, and all entry VFS paths.
    pub fn begin(manifest_json: &[u8]) -> Result<Self, StreamError> {
        let manifest = PackManifest::from_json_bytes(manifest_json)?;
        let cap = manifest.entries.len();
        Ok(Self {
            manifest,
            assets: HashMap::with_capacity(cap),
            lua_scripts: HashMap::new(),
        })
    }

    /// Number of entries declared in the staged manifest.
    #[inline]
    pub fn expected_entries(&self) -> usize {
        self.manifest.entries.len()
    }

    /// Verifies and decodes one wire blob for all manifest entries matching `sha256_hex`.
    ///
    /// Runs all 4 security guards via [`verify_and_decode_blob`]; returns the number of
    /// manifest entries satisfied by this blob.
    pub fn push_blob(&mut self, sha256_hex: &str, wire_bytes: &[u8]) -> Result<usize, StreamError> {
        let target_sha = sha256_hex.to_ascii_lowercase();
        let matching: Vec<_> = self
            .manifest
            .entries
            .iter()
            .filter(|e| e.sha256.eq_ignore_ascii_case(&target_sha))
            .cloned()
            .collect();
        if matching.is_empty() {
            return Err(StreamError::Sha256Mismatch {
                expected: "manifest entry sha256".into(),
                actual: target_sha,
            });
        }

        let mut satisfied = 0usize;
        for entry in &matching {
            let (norm_path, decoded) = verify_and_decode_blob(entry, wire_bytes)?;
            if entry.codec == AssetCodec::Lua {
                let script = String::from_utf8(decoded.clone())
                    .map_err(|e| StreamError::Codec(format!("Lua UTF-8 error: {e}")))?;
                self.lua_scripts.insert(norm_path.clone(), script);
            }
            self.assets.insert(
                norm_path.clone(),
                Arc::new(DecodedAsset {
                    logical_path: norm_path,
                    codec: entry.codec,
                    sha256: target_sha.clone(),
                    bytes: decoded,
                }),
            );
            satisfied += 1;
        }
        Ok(satisfied)
    }

    /// Finalizes the staging session once all manifest entries are verified and decoded.
    pub fn commit(self) -> Result<Arc<MountedPack>, StreamError> {
        for entry in &self.manifest.entries {
            let norm = lf2_stream::sanitize_vfs_path(&entry.logical_path)?;
            if !self.assets.contains_key(&norm) {
                return Err(StreamError::Codec(format!(
                    "missing blob for manifest entry '{norm}' (sha256={})",
                    entry.sha256
                )));
            }
        }
        Ok(Arc::new(MountedPack {
            pack_id: self.manifest.pack_id,
            schema_version: self.manifest.schema_version,
            manifest_root_sha256: self.manifest.manifest_root_sha256,
            dependencies: self.manifest.dependencies,
            assets: self.assets,
            lua_scripts: self.lua_scripts,
        }))
    }
}

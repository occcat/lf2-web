//! `lf2-stream` — 100% pure-Rust content-addressed dynamic asset streaming &
//! four-layer security sandbox (SHA-256 pre-decompression integrity, `ruzstd` /
//! `flate2` anti-zip-bomb `Read::take`, strict lowercase POSIX path sanitizer,
//! untrusted `lf2-lua` hook validation) with `ArcSwap` tick-boundary mounting.

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

#[cfg(not(target_arch = "wasm32"))]
pub mod borrowed;
pub mod error;
#[cfg(not(target_arch = "wasm32"))]
pub mod loader;
pub mod manifest;
pub mod mount;
#[cfg(not(target_arch = "wasm32"))]
pub mod relay;
pub mod security;
pub mod share;

#[cfg(not(target_arch = "wasm32"))]
pub use borrowed::{Borrowed, BorrowedStore};
pub use error::StreamError;
#[cfg(not(target_arch = "wasm32"))]
pub use loader::{CasDiskCache, FetchStats, NativePackLoader};
pub use manifest::{AssetCodec, PackEntry, PackManifest, PACK_SCHEMA_VERSION};
pub use mount::{DecodedAsset, MountedAssetDb, MountedPack, PendingMountQueue};
#[cfg(not(target_arch = "wasm32"))]
pub use relay::{FileRelay, Refusal, Want};
pub use security::{
    compress_zstd_pure, decode_wav_delta_pcm, decompress_zlib_capped, decompress_zstd_capped,
    encode_wav_delta_pcm, sanitize_vfs_path, sha256_hex, validate_untrusted_lua,
    verify_and_decode_blob, verify_sha256, ZSTD_MAGIC,
};
pub use share::{
    check_file, record_head, GuestList, Records, ShareSet, SharedFile, SharedManifest,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    /// Builds a valid synthetic 16-bit PCM WAV file for Delta-PCM round-trip testing.
    fn make_synthetic_wav(num_samples: usize) -> Vec<u8> {
        let data_bytes = (num_samples * 2) as u32;
        let riff_size = 36 + data_bytes;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&riff_size.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt size
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM tag = 1
        wav.extend_from_slice(&1u16.to_le_bytes()); // Mono
        wav.extend_from_slice(&22050u32.to_le_bytes()); // Sample rate
        wav.extend_from_slice(&(22050u32 * 2).to_le_bytes()); // Byte rate
        wav.extend_from_slice(&2u16.to_le_bytes()); // Block align
        wav.extend_from_slice(&16u16.to_le_bytes()); // Bits per sample
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..num_samples {
            // Smooth triangle waveform (highly compressible with 1st-order Delta-PCM!)
            let phase = (i % 64) as i32;
            let sample = if phase < 32 {
                (phase * 900 - 14_400) as i16
            } else {
                ((64 - phase) * 900 - 14_400) as i16
            };
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        wav
    }

    /// Generates a valid pure-Rust RFC 8878 Zstd RLE frame (~518 bytes) that
    /// decompresses to `total_bytes` (e.g. 16 MiB) of zero bytes for anti-zip-bomb tests.
    fn build_zstd_rle_zip_bomb(total_bytes: usize) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&ZSTD_MAGIC);
        // Frame_Header_Descriptor = 0x00 (no FCS, 1-byte Window_Descriptor follows)
        out.push(0x00);
        // Window_Descriptor = 0x38 -> exponent = 7 => window_size = 1 << (10 + 7) = 128 KiB
        out.push(0x38);

        let mut remaining = total_bytes;
        const MAX_BLOCK: usize = 128 * 1024;
        while remaining > 0 {
            let block_size = remaining.min(MAX_BLOCK);
            remaining -= block_size;
            let last_flag: u32 = if remaining == 0 { 1 } else { 0 };
            // Block_Type = 1 (RLE_Block)
            let hdr: u32 = ((block_size as u32) << 3) | (1u32 << 1) | last_flag;
            out.push((hdr & 0xFF) as u8);
            out.push(((hdr >> 8) & 0xFF) as u8);
            out.push(((hdr >> 16) & 0xFF) as u8);
            out.push(0x00); // Repeated symbol
        }
        out
    }

    /// Minimal ephemeral `127.0.0.1:0` HTTP/1.1 static server for live streaming tests.
    struct EphemeralHttpServer {
        addr: SocketAddr,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl EphemeralHttpServer {
        fn start(routes: HashMap<String, Vec<u8>>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
            let addr = listener.local_addr().unwrap();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_bg = Arc::clone(&stop);
            let routes = Arc::new(routes);

            let handle = thread::spawn(move || {
                while !stop_bg.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let routes = Arc::clone(&routes);
                            thread::spawn(move || {
                                let _ = stream.set_nonblocking(false);
                                let _ = stream.set_nodelay(true);
                                let mut reader = BufReader::new(stream.try_clone().unwrap());
                                let mut req_line = String::new();
                                if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                                    return;
                                }
                                let mut hdr_line = String::new();
                                loop {
                                    hdr_line.clear();
                                    if reader.read_line(&mut hdr_line).unwrap_or(0) == 0
                                        || hdr_line == "\r\n"
                                        || hdr_line == "\n"
                                    {
                                        break;
                                    }
                                }
                                let path = req_line
                                    .split_whitespace()
                                    .nth(1)
                                    .unwrap_or("/")
                                    .trim_start_matches('/');
                                if let Some(body) = routes.get(path) {
                                    let hdr = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        body.len()
                                    );
                                    let _ = stream.write_all(hdr.as_bytes());
                                    let _ = stream.write_all(body);
                                } else {
                                    let _ = stream.write_all(
                                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                    );
                                }
                            });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_micros(200));
                        }
                        Err(_) => break,
                    }
                }
            });

            Self {
                addr,
                stop,
                handle: Some(handle),
            }
        }
    }

    impl Drop for EphemeralHttpServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let _ = TcpStream::connect(self.addr);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    #[test]
    fn delta_pcm_wav_roundtrip_is_bit_exact() {
        let orig = make_synthetic_wav(2048);
        let delta = encode_wav_delta_pcm(&orig);
        assert_ne!(delta, orig, "delta transform should alter PCM payload");
        let restored = decode_wav_delta_pcm(delta);
        assert_eq!(restored, orig, "1st-order Delta-PCM must be 100% lossless");
    }

    #[test]
    fn live_http_character_bundle_streaming_cas_and_arcswap_mount() {
        // Prepare a complete synthetic character bundle (dat + bmp + dpcm wav + lua).
        let dat_raw = b"<bmp_begin>\nname: Shadow\n<bmp_end>\n<frame> 0 standing\n<frame_end>\n";
        let bmp_raw = vec![0x42u8, 0x4D, 0x00, 0x01, 0x02, 0x03, 0xFF, 0xAA];
        let wav_raw = make_synthetic_wav(1024);
        let lua_raw = br#"
return lf2.register_character({
  id = "mod:stream_shadow",
  name = "Stream Shadow",
  frames = { [0] = { pic = 0, state = 0, wait = 5, next = 0 } },
  hooks = {
    on_tick = function(ctx, self)
      self.vars.ticks = (self.vars.ticks or 0) + 1
    end,
  },
})
"#;

        let dat_wire = compress_zstd_pure(dat_raw);
        let bmp_wire = compress_zstd_pure(&bmp_raw);
        let wav_wire = compress_zstd_pure(&encode_wav_delta_pcm(&wav_raw));
        let lua_wire = compress_zstd_pure(lua_raw);

        let entries = vec![
            PackEntry {
                logical_path: "data/stream_shadow.dat".into(),
                sha256: sha256_hex(&dat_wire),
                codec: AssetCodec::PlainZstdDat,
                compressed_bytes: dat_wire.len(),
                raw_bytes_cap: dat_raw.len() + 1024,
            },
            PackEntry {
                logical_path: "sprite/mods/shadow_0.bmp".into(),
                sha256: sha256_hex(&bmp_wire),
                codec: AssetCodec::ZstdBmp,
                compressed_bytes: bmp_wire.len(),
                raw_bytes_cap: bmp_raw.len() + 1024,
            },
            PackEntry {
                logical_path: "data/sfx/shadow_slash.wav".into(),
                sha256: sha256_hex(&wav_wire),
                codec: AssetCodec::DpcmZstdWav,
                compressed_bytes: wav_wire.len(),
                raw_bytes_cap: wav_raw.len() + 1024,
            },
            PackEntry {
                logical_path: "scripts/stream_shadow.lua".into(),
                sha256: sha256_hex(&lua_wire),
                codec: AssetCodec::Lua,
                compressed_bytes: lua_wire.len(),
                raw_bytes_cap: lua_raw.len() + 1024,
            },
        ];
        let manifest =
            PackManifest::new("mod.stream_shadow.v1", vec!["core.base.v1".into()], entries);
        let manifest_json = manifest.to_json_pretty().unwrap();

        let mut routes = HashMap::new();
        routes.insert("pack.json".into(), manifest_json);
        routes.insert(format!("blobs/{}", sha256_hex(&dat_wire)), dat_wire);
        routes.insert(format!("blobs/{}", sha256_hex(&bmp_wire)), bmp_wire);
        routes.insert(format!("blobs/{}", sha256_hex(&wav_wire)), wav_wire);
        routes.insert(format!("blobs/{}", sha256_hex(&lua_wire)), lua_wire);

        let server = EphemeralHttpServer::start(routes);
        let base_url = format!("http://{}", server.addr);

        let cas_dir =
            std::env::temp_dir().join(format!("lf2_stream_cas_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cas_dir);
        let cache = CasDiskCache::new(&cas_dir).unwrap();
        let loader = NativePackLoader::new(Some(cache));
        let queue = Arc::new(PendingMountQueue::new());

        // Pass 1: Background HTTP stream -> tick-boundary ArcSwap mount.
        let handle = loader.spawn_fetch_pack(&base_url, Arc::clone(&queue));
        let stats1 = handle.join().unwrap().unwrap();
        assert_eq!(stats1.blobs_from_http, 4);
        assert_eq!(stats1.blobs_from_cache, 0);
        assert_eq!(queue.pending_len(), 1);
        assert_eq!(queue.snapshot().generation, 0);

        let mounted = queue.drain_and_swap();
        assert_eq!(mounted, vec!["mod.stream_shadow.v1".to_owned()]);
        let db = queue.snapshot();
        assert_eq!(db.generation, 1);
        assert_eq!(
            db.get_asset("data/stream_shadow.dat").unwrap().bytes,
            dat_raw
        );
        assert_eq!(
            db.get_asset("sprite/mods/shadow_0.bmp").unwrap().bytes,
            bmp_raw
        );
        assert_eq!(
            db.get_asset("data/sfx/shadow_slash.wav").unwrap().bytes,
            wav_raw
        );
        assert!(db
            .get_pack("mod.stream_shadow.v1")
            .unwrap()
            .lua_scripts
            .contains_key("scripts/stream_shadow.lua"));

        // Pass 2: Second fetch hits local CAS disk cache for all 4 blobs (0 HTTP blob transfers)!
        let (_pack2, stats2) = loader.fetch_and_decode_pack(&base_url).unwrap();
        assert_eq!(stats2.blobs_from_cache, 4);
        assert_eq!(stats2.blobs_from_http, 0);

        let _ = std::fs::remove_dir_all(&cas_dir);
    }

    #[test]
    fn adversarial_four_layer_security_guards() {
        // Guard 1: 1-bit SHA-256 tamper rejection BEFORE decompression
        let good_payload = compress_zstd_pure(b"legitimate character data");
        let good_sha = sha256_hex(&good_payload);
        let mut tampered = good_payload.clone();
        let mid = tampered.len() / 2;
        tampered[mid] ^= 0x01; // Flip 1 single bit
        let entry1 = PackEntry {
            logical_path: "data/char.dat".into(),
            sha256: good_sha,
            codec: AssetCodec::PlainZstdDat,
            compressed_bytes: good_payload.len(),
            raw_bytes_cap: 4096,
        };
        let err1 = verify_and_decode_blob(&entry1, &tampered).unwrap_err();
        assert!(
            matches!(err1, StreamError::Sha256Mismatch { .. }),
            "expected Sha256Mismatch, got {err1:?}"
        );

        // Guard 2: 16 MiB Zstd zip-bomb with VALID SHA-256 halted at cap + 1 bytes
        let bomb_16mib = build_zstd_rle_zip_bomb(16 * 1024 * 1024);
        assert!(
            bomb_16mib.len() < 1024,
            "16 MiB RLE Zstd bomb should be < 1 KiB, got {}",
            bomb_16mib.len()
        );
        let cap = 256 * 1024;
        let entry2 = PackEntry {
            logical_path: "data/bomb.dat".into(),
            sha256: sha256_hex(&bomb_16mib),
            codec: AssetCodec::PlainZstdDat,
            compressed_bytes: bomb_16mib.len(),
            raw_bytes_cap: cap,
        };
        let err2 = verify_and_decode_blob(&entry2, &bomb_16mib).unwrap_err();
        assert!(
            matches!(err2, StreamError::DecompressCapExceeded { cap: c, read_bytes: r } if c == cap && r == cap + 1),
            "expected DecompressCapExceeded at cap+1, got {err2:?}"
        );

        // Guard 3: Path sanitizer normalizes valid Windows paths & rejects all 6 traversal vectors
        assert_eq!(
            sanitize_vfs_path(r"Sprite\Kate\Kate_0.BMP").unwrap(),
            "sprite/kate/kate_0.bmp"
        );
        let bad_paths = [
            "../etc/passwd",
            "/etc/passwd",
            r"sprite\kate\..\..\evil.bmp",
            r"C:\Windows\System32\cmd.exe",
            "data/kate\0.dat",
            "",
        ];
        for bp in &bad_paths {
            assert!(
                matches!(sanitize_vfs_path(bp), Err(StreamError::InvalidPath(_))),
                "malicious path {bp:?} was not rejected"
            );
        }

        // Guard 4: Untrusted remote Lua validation rejects proxy overwrite, infinite loop,
        // memory bomb, AND malicious `on_tick` hook!
        let bad_lua_scripts = [
            (
                "proxy_overwrite.lua",
                "lf2.register_character = function() end",
            ),
            ("global_escape.lua", "pwned_global = 1337"),
            ("load_infinite_loop.lua", "while true do end"),
            (
                "tick_infinite_loop.lua",
                r#"
                lf2.register_character({
                  id = "mod:evil_loop",
                  hooks = { on_tick = function(ctx, self) while true do end end }
                })
                "#,
            ),
            (
                "mem_bomb.lua",
                r#"
                local s = string.rep("0123456789abcdef", 256)
                local t = {}
                while true do t[#t + 1] = s .. tostring(#t) end
                "#,
            ),
        ];
        for (name, src) in bad_lua_scripts {
            let wire = compress_zstd_pure(src.as_bytes());
            let entry = PackEntry {
                logical_path: format!("scripts/{name}"),
                sha256: sha256_hex(&wire),
                codec: AssetCodec::Lua,
                compressed_bytes: wire.len(),
                raw_bytes_cap: 64 * 1024,
            };
            let res = verify_and_decode_blob(&entry, &wire);
            assert!(
                matches!(res, Err(StreamError::LuaSandboxViolation(_))),
                "malicious Lua `{name}` MUST be rejected with LuaSandboxViolation, got {res:?}"
            );
        }
    }
}

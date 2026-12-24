//! End-to-end Milestone M7 integration tests:
//! 1. Live `127.0.0.1:0` HTTP pack streaming -> `NativePackLoader` -> `Lf2App::mount_queue()` ->
//!    tick-boundary zero-frame-drop mount into VFS, `AssetDb`, `LuaSandbox`, `AudioMixer`, and roster.
//! 2. 3-step Wasm pack staging API (`pack_begin`, `pack_push_blob`, `pack_commit`).
//! 3. All 4 adversarial security rejections (1-bit SHA-256 tamper, 16 MiB Zstd zip-bomb,
//!    path traversal, malicious infinite-loop/global-overwrite Lua) leaving live `Lf2App` untouched.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use lf2_app::Lf2App;
use lf2_core::Edition;
use lf2_stream::{
    compress_zstd_pure, encode_wav_delta_pcm, sha256_hex, AssetCodec, CasDiskCache,
    NativePackLoader, PackEntry, PackManifest, StreamError, ZSTD_MAGIC,
};

fn make_synthetic_wav(num_samples: usize) -> Vec<u8> {
    let data_bytes = (num_samples * 2) as u32;
    let riff_size = 36 + data_bytes;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&22050u32.to_le_bytes());
    wav.extend_from_slice(&(22050u32 * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..num_samples {
        let s = ((i % 32) as i16 - 16) * 512;
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}

fn build_zstd_rle_zip_bomb(total_bytes: usize) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&ZSTD_MAGIC);
    out.push(0x00);
    out.push(0x38);
    let mut remaining = total_bytes;
    const MAX_BLOCK: usize = 128 * 1024;
    while remaining > 0 {
        let block_size = remaining.min(MAX_BLOCK);
        remaining -= block_size;
        let last_flag: u32 = if remaining == 0 { 1 } else { 0 };
        let hdr: u32 = ((block_size as u32) << 3) | (1u32 << 1) | last_flag;
        out.push((hdr & 0xFF) as u8);
        out.push(((hdr >> 8) & 0xFF) as u8);
        out.push(((hdr >> 16) & 0xFF) as u8);
        out.push(0x00);
    }
    out
}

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
                            let mut hdr = String::new();
                            loop {
                                hdr.clear();
                                if reader.read_line(&mut hdr).unwrap_or(0) == 0
                                    || hdr == "\r\n"
                                    || hdr == "\n"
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
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                );
                                let _ = stream.write_all(resp.as_bytes());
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
fn live_http_pack_mounts_into_lf2_app_at_tick_boundary_and_joins_roster() {
    let lua_src = br#"
    lf2.register_character({
      id = "mod:crimson_ronin",
      name = "Crimson Ronin",
      head = { walking_speed = 5.2, running_speed = 9.5, jump_height = -16.0 },
      frames = {
        [0] = { pic = 0, state = 0, wait = 5, next = 0, centerx = 40, centery = 79 },
      },
      hooks = {
        on_tick = function(ctx, self)
          self.vars.ronin_ticks = (self.vars.ronin_ticks or 0) + 1
        end,
      },
    })
    "#;
    let wav_raw = make_synthetic_wav(512);
    let bmp_raw = vec![0x42u8, 0x4D, 0x10, 0x00, 0x00, 0x00, 0xAA, 0xBB];

    let lua_wire = compress_zstd_pure(lua_src);
    let wav_wire = compress_zstd_pure(&encode_wav_delta_pcm(&wav_raw));
    let bmp_wire = compress_zstd_pure(&bmp_raw);

    let manifest = PackManifest::new(
        "mod.crimson_ronin.v1",
        vec![],
        vec![
            PackEntry {
                logical_path: "scripts/crimson_ronin.lua".into(),
                sha256: sha256_hex(&lua_wire),
                codec: AssetCodec::Lua,
                compressed_bytes: lua_wire.len(),
                raw_bytes_cap: lua_src.len() + 512,
            },
            PackEntry {
                logical_path: "data/sfx/ronin_slash.wav".into(),
                sha256: sha256_hex(&wav_wire),
                codec: AssetCodec::DpcmZstdWav,
                compressed_bytes: wav_wire.len(),
                raw_bytes_cap: wav_raw.len() + 512,
            },
            PackEntry {
                logical_path: "sprite/mods/ronin_0.bmp".into(),
                sha256: sha256_hex(&bmp_wire),
                codec: AssetCodec::ZstdBmp,
                compressed_bytes: bmp_wire.len(),
                raw_bytes_cap: bmp_raw.len() + 512,
            },
        ],
    );
    let manifest_json = manifest.to_json_pretty().unwrap();

    let mut routes = HashMap::new();
    routes.insert("pack.json".into(), manifest_json.clone());
    routes.insert(format!("blobs/{}", sha256_hex(&lua_wire)), lua_wire.clone());
    routes.insert(format!("blobs/{}", sha256_hex(&wav_wire)), wav_wire.clone());
    routes.insert(format!("blobs/{}", sha256_hex(&bmp_wire)), bmp_wire.clone());

    let server = EphemeralHttpServer::start(routes);
    let base_url = format!("http://{}", server.addr);

    let cas_dir = std::env::temp_dir().join(format!("lf2_app_stream_cas_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cas_dir);

    let mut app = Lf2App::new(Edition::Vanilla, false);
    let loader = NativePackLoader::new(Some(CasDiskCache::new(&cas_dir).unwrap()));
    let handle = loader.spawn_fetch_pack(&base_url, app.mount_queue());
    let stats = handle.join().unwrap().unwrap();
    assert_eq!(stats.blobs_from_http, 3);
    assert_eq!(app.mount_queue.pending_len(), 1);

    // Tick boundary drains PendingMountQueue -> VFS + AssetDb + Audio + LuaSandbox + Roster!
    app.step_one_tick();
    assert_eq!(app.mount_queue.pending_len(), 0);
    assert_eq!(
        app.vfs.read_file("data/sfx/ronin_slash.wav"),
        Some(wav_raw.as_slice())
    );
    assert_eq!(
        app.vfs.read_file("sprite/mods/ronin_0.bmp"),
        Some(bmp_raw.as_slice())
    );

    let db = app.db.as_ref().expect("AssetDb populated by remote pack");
    let ronin_id = db
        .resolve_entity_numeric_id("mod:crimson_ronin")
        .expect("Crimson Ronin registered in AssetDb");
    assert!(
        db.roster
            .iter()
            .any(|r| r.id == ronin_id && r.name == "Crimson Ronin"),
        "Crimson Ronin must appear in live selectable roster"
    );

    // Also verify 3-step Wasm staging API (pack_begin -> pack_push_blob -> pack_commit)
    let mut wasm_app = Lf2App::new(Edition::Vanilla, true);
    assert_eq!(wasm_app.pack_begin(&manifest_json).unwrap(), 3);
    assert_eq!(
        wasm_app
            .pack_push_blob(&sha256_hex(&lua_wire), &lua_wire)
            .unwrap(),
        1
    );
    assert_eq!(
        wasm_app
            .pack_push_blob(&sha256_hex(&wav_wire), &wav_wire)
            .unwrap(),
        1
    );
    assert_eq!(
        wasm_app
            .pack_push_blob(&sha256_hex(&bmp_wire), &bmp_wire)
            .unwrap(),
        1
    );
    assert_eq!(wasm_app.pack_commit().unwrap(), "mod.crimson_ronin.v1");
    assert!(wasm_app
        .db
        .as_ref()
        .unwrap()
        .resolve_entity_numeric_id("mod:crimson_ronin")
        .is_some());

    let _ = std::fs::remove_dir_all(&cas_dir);
}

#[test]
fn lf2_app_rejects_all_four_adversarial_pack_attacks_without_contamination() {
    let mut app = Lf2App::new(Edition::Vanilla, true);

    // 1. 1-bit SHA-256 tamper rejected before decompression
    let wire = compress_zstd_pure(b"good payload");
    let sha = sha256_hex(&wire);
    let m1 = PackManifest::new(
        "attack.sha",
        vec![],
        vec![PackEntry {
            logical_path: "data/tamper.dat".into(),
            sha256: sha.clone(),
            codec: AssetCodec::PlainZstdDat,
            compressed_bytes: wire.len(),
            raw_bytes_cap: 1024,
        }],
    );
    app.pack_begin(&m1.to_json_pretty().unwrap()).unwrap();
    let mut tampered = wire.clone();
    tampered[0] ^= 0x01;
    assert!(matches!(
        app.pack_push_blob(&sha, &tampered),
        Err(StreamError::Sha256Mismatch { .. })
    ));
    assert!(app.pack_commit().is_err());
    assert!(!app.vfs.exists("data/tamper.dat"));

    // 2. 16 MiB Zstd zip-bomb with valid SHA-256 halted at cap + 1 bytes
    let bomb = build_zstd_rle_zip_bomb(16 * 1024 * 1024);
    let bomb_sha = sha256_hex(&bomb);
    let m2 = PackManifest::new(
        "attack.zipbomb",
        vec![],
        vec![PackEntry {
            logical_path: "data/bomb.dat".into(),
            sha256: bomb_sha.clone(),
            codec: AssetCodec::PlainZstdDat,
            compressed_bytes: bomb.len(),
            raw_bytes_cap: 64 * 1024,
        }],
    );
    app.pack_begin(&m2.to_json_pretty().unwrap()).unwrap();
    assert!(matches!(
        app.pack_push_blob(&bomb_sha, &bomb),
        Err(StreamError::DecompressCapExceeded {
            cap: 65536,
            read_bytes: 65537
        })
    ));
    assert!(app.pack_commit().is_err());
    assert!(!app.vfs.exists("data/bomb.dat"));

    // 3. Path traversal rejected at pack_begin
    let bad_manifest = PackManifest::new(
        "attack.traversal",
        vec![],
        vec![PackEntry {
            logical_path: "../etc/passwd".into(),
            sha256: sha.clone(),
            codec: AssetCodec::Raw,
            compressed_bytes: wire.len(),
            raw_bytes_cap: 1024,
        }],
    );
    assert!(matches!(
        app.pack_begin(&bad_manifest.to_json_pretty().unwrap()),
        Err(StreamError::InvalidPath(_))
    ));

    // 4. Malicious Lua (infinite loop + global overwrite) rejected before mount
    for (id, bad_lua) in [
        ("attack.lua_loop", "while true do end"),
        ("attack.lua_global", "pwned = 42"),
        (
            "attack.lua_proxy",
            "lf2.register_character = function() end",
        ),
    ] {
        let bad_wire = compress_zstd_pure(bad_lua.as_bytes());
        let bad_sha = sha256_hex(&bad_wire);
        let m4 = PackManifest::new(
            id,
            vec![],
            vec![PackEntry {
                logical_path: format!("scripts/{id}.lua"),
                sha256: bad_sha.clone(),
                codec: AssetCodec::Lua,
                compressed_bytes: bad_wire.len(),
                raw_bytes_cap: 8192,
            }],
        );
        app.pack_begin(&m4.to_json_pretty().unwrap()).unwrap();
        assert!(matches!(
            app.pack_push_blob(&bad_sha, &bad_wire),
            Err(StreamError::LuaSandboxViolation(_))
        ));
        assert!(app.pack_commit().is_err());
    }

    assert_eq!(
        app.vfs.file_count(),
        0,
        "live VFS must remain 100% clean after all 4 attacks"
    );
    assert_eq!(app.lua.registry().entity_count(), 0);
}

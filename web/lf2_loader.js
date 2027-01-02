/* Zero-dependency pure-Rust LF2 WebAssembly loader (classic IIFE, no ESM import/export). */
(function (global) {
  'use strict';

  var FB_W = 794;
  var FB_H = 550;
  var FB_BYTES = FB_W * FB_H * 4;

  var WEB_EXPORTS = [
    'lf2_web_unlock_lf2net',
    'lf2_web_toggle_hitbox_debug',
    'lf2_web_set_sprite_smoothing',
    'lf2_web_set_ground_blend',
    'lf2_web_set_subtick_interpolation',
    'lf2_web_set_clean_bgm',
    'lf2_web_set_edition_index',
    'lf2_web_set_guests',
    'lf2_web_reload_edition',
    'lf2_web_set_p1_preset',
    'lf2_web_set_master_volume',
    'lf2_web_set_random_seed',
    'lf2_web_test_sound',
    'lf2_web_refill_mp',
    'lf2_web_trigger_p1_frame',
    'lf2_web_send_vk',
    'lf2_web_quick_vs',
    'lf2_web_quick_stage',
    'lf2_web_get_state_json',
    'lf2_web_asset_layers',
    'lf2_web_battle_assets',
    'lf2_web_expect_files',
    'lf2_web_wanted_files',
    'lf2_web_online_options',
    'lf2_web_online_build',
    'lf2_web_online_start_hp',
    'lf2_web_online_begin',
    'lf2_web_online_step',
    'lf2_web_online_receive',
    'lf2_web_online_play',
    'lf2_web_online_pace',
    'lf2_web_online_input',
    'lf2_web_online_clear_input',
    'lf2_web_online_catchup',
    'lf2_web_online_hash',
    'lf2_web_online_end',
    'lf2_web_set_mouse',
    'lf2_web_pad_connect',
    'lf2_web_pad_disconnect',
    'lf2_web_pad_button',
    'lf2_web_pad_stick',
    'lf2_web_touch_settings',
    'lf2_web_touch',
    'lf2_web_touch_release',
    'lf2_web_touch_json',
    'lf2_web_player_action'
  ];

  var CODE_TO_VK = {
    Backspace: 0x08, Tab: 0x09, Enter: 0x0D, NumpadEnter: 0x0D,
    ShiftLeft: 0x10, ShiftRight: 0x10, ControlLeft: 0x11, ControlRight: 0x11,
    AltLeft: 0x12, AltRight: 0x12, Pause: 0x13, CapsLock: 0x14, Escape: 0x1B,
    Space: 0x20, PageUp: 0x21, PageDown: 0x22, End: 0x23, Home: 0x24,
    ArrowLeft: 0x25, ArrowUp: 0x26, ArrowRight: 0x27, ArrowDown: 0x28,
    Insert: 0x2D, Delete: 0x2E,
    Numpad0: 0x60, Numpad1: 0x61, Numpad2: 0x62, Numpad3: 0x63, Numpad4: 0x64,
    Numpad5: 0x65, Numpad6: 0x66, Numpad7: 0x67, Numpad8: 0x68, Numpad9: 0x69,
    NumpadMultiply: 0x6A, NumpadAdd: 0x6B, NumpadSubtract: 0x6D,
    NumpadDecimal: 0x6E, NumpadDivide: 0x6F,
    F1: 0x70, F2: 0x71, F3: 0x72, F4: 0x73, F5: 0x74, F6: 0x75,
    F7: 0x76, F8: 0x77, F9: 0x78, F10: 0x79, F11: 0x7A, F12: 0x7B,
    NumLock: 0x90, ScrollLock: 0x91,
    Semicolon: 0xBA, Equal: 0xBB, Comma: 0xBC, Minus: 0xBD,
    Period: 0xBE, Slash: 0xBF, Backquote: 0xC0,
    BracketLeft: 0xDB, Backslash: 0xDC, BracketRight: 0xDD, Quote: 0xDE
  };
  for (var ci = 0; ci < 26; ci++) {
    CODE_TO_VK['Key' + String.fromCharCode(65 + ci)] = 0x41 + ci;
  }
  for (var di = 0; di < 10; di++) {
    CODE_TO_VK['Digit' + di] = 0x30 + di;
  }

  function eventToVk(e) {
    if (e && e.code && Object.prototype.hasOwnProperty.call(CODE_TO_VK, e.code)) {
      return CODE_TO_VK[e.code];
    }
    var kc = e && (e.keyCode || e.which) ? (e.keyCode || e.which) : 0;
    return kc > 0 && kc <= 255 ? kc : 0;
  }

  function normalizePath(p) {
    var s = String(p || '').replace(/\\/g, '/').replace(/\/+/g, '/');
    if (!s.startsWith('/')) s = '/' + s;
    if (s.length > 1 && s.endsWith('/')) s = s.slice(0, -1);
    return s;
  }

  function fsError(code, errno, path) {
    var err = new Error(code + ': ' + path);
    err.code = code;
    err.errno = errno;
    return err;
  }

  function getScriptPrefix() {
    try {
      var cur = global.document && global.document.currentScript;
      if (cur && cur.src) {
        return cur.src.slice(0, cur.src.lastIndexOf('/') + 1);
      }
    } catch (_) {}
    return '';
  }

  var Module = (global.Module && typeof global.Module === 'object') ? global.Module : {};
  global.Module = Module;

  var enc = new TextEncoder();
  var dec = new TextDecoder('utf-8');

  var wasmExports = null;
  var wasmReady = false;
  var stagedDirs = new Set(['/']);
  var stagedFiles = new Map();

  // Always obtain a fresh view after any Wasm call (safe across memory.grow).
  function memU8() {
    return new Uint8Array(wasmExports.memory.buffer);
  }

  function withTempBytes(bytes, fn) {
    var len = bytes.length;
    var ptr = 0;
    if (len > 0) {
      ptr = wasmExports.lf2_vfs_alloc(len);
      if (!ptr) throw new Error('lf2_vfs_alloc(' + len + ') failed');
      memU8().set(bytes, ptr);
    }
    try {
      return fn(ptr, len);
    } finally {
      if (len > 0) wasmExports.lf2_vfs_free(ptr, len);
    }
  }

  function vfsMkdir(path) {
    var norm = normalizePath(path);
    if (!wasmReady) {
      if (stagedDirs.has(norm)) throw fsError('EEXIST', 20, norm);
      stagedDirs.add(norm);
      return;
    }
    var rc = withTempBytes(enc.encode(norm), function (pp, pn) {
      return wasmExports.lf2_vfs_mkdir(pp, pn);
    });
    if (rc === -17) throw fsError('EEXIST', 20, norm);
  }

  function vfsMkdirTree(path) {
    var norm = normalizePath(path);
    var parts = norm.split('/');
    var cur = '';
    for (var i = 0; i < parts.length; i++) {
      if (!parts[i]) continue;
      cur += '/' + parts[i];
      try { vfsMkdir(cur); } catch (err) {
        if (!err || err.code !== 'EEXIST') throw err;
      }
    }
  }

  function vfsWriteFile(path, data) {
    var norm = normalizePath(path);
    var bytes = typeof data === 'string'
      ? enc.encode(data)
      : (data instanceof Uint8Array ? data : new Uint8Array(data));
    if (!wasmReady) {
      stagedFiles.set(norm, bytes.slice());
      return;
    }
    var rc = withTempBytes(enc.encode(norm), function (pp, pn) {
      return withTempBytes(bytes, function (dp, dn) {
        return wasmExports.lf2_vfs_write(pp, pn, dp, dn);
      });
    });
    if (rc < 0) throw fsError('EIO', 29, norm);
  }

  function vfsReadFile(path) {
    var norm = normalizePath(path);
    if (!wasmReady) {
      if (!stagedFiles.has(norm)) throw fsError('ENOENT', 44, norm);
      return stagedFiles.get(norm).slice();
    }
    return withTempBytes(enc.encode(norm), function (pp, pn) {
      var len = wasmExports.lf2_vfs_read_len(pp, pn);
      if (len < 0) throw fsError('ENOENT', 44, norm);
      if (len === 0) return new Uint8Array(0);
      var ptr = wasmExports.lf2_vfs_read_ptr(pp, pn);
      if (!ptr) throw fsError('ENOENT', 44, norm);
      return memU8().slice(ptr, ptr + len);
    });
  }

  function vfsUnlink(path) {
    var norm = normalizePath(path);
    if (!wasmReady) {
      if (!stagedFiles.delete(norm)) throw fsError('ENOENT', 44, norm);
      return;
    }
    var rc = withTempBytes(enc.encode(norm), function (pp, pn) {
      return wasmExports.lf2_vfs_unlink(pp, pn);
    });
    if (rc !== 0) throw fsError('ENOENT', 44, norm);
  }

  function flushStagedVfs() {
    stagedDirs.forEach(function (dir) {
      if (dir !== '/') {
        try { vfsMkdirTree(dir); } catch (_) {}
      }
    });
    stagedFiles.forEach(function (bytes, filePath) {
      var slash = filePath.lastIndexOf('/');
      if (slash > 0) vfsMkdirTree(filePath.slice(0, slash));
      vfsWriteFile(filePath, bytes);
    });
    stagedDirs.clear();
    stagedFiles.clear();
  }

  Module.FS = {
    mkdir: vfsMkdir,
    mkdirTree: vfsMkdirTree,
    writeFile: vfsWriteFile,
    readFile: vfsReadFile,
    unlink: vfsUnlink
  };

  function utf8ToString(ptr) {
    if (!ptr || !wasmExports) return '';
    var u8 = memU8();
    var end = ptr >>> 0;
    while (end < u8.length && u8[end] !== 0) end++;
    return dec.decode(u8.subarray(ptr >>> 0, end));
  }

  Module.UTF8ToString = utf8ToString;

  function ccall(name, returnType, argTypes, args) {
    if (!wasmExports) throw new Error('LF2 Wasm runtime is not initialized');
    var fn = wasmExports[name] || Module['_' + name];
    if (typeof fn !== 'function') throw new Error('Missing Wasm export: ' + name);
    var types = argTypes || [];
    var values = args || [];
    var temps = [];
    var callArgs = [];
    try {
      for (var i = 0; i < values.length; i++) {
        var t = types[i] || 'number';
        var v = values[i];
        if (t === 'string') {
          var encoded = enc.encode(String(v == null ? '' : v));
          var n = encoded.length + 1;
          var ptr = wasmExports.lf2_vfs_alloc(n);
          if (!ptr) throw new Error('lf2_vfs_alloc failed for string argument');
          var view = memU8();
          view.set(encoded, ptr);
          view[ptr + encoded.length] = 0;
          temps.push([ptr, n]);
          callArgs.push(ptr);
        } else if (t === 'array') {
          var arr = v instanceof Uint8Array ? v : new Uint8Array(v || []);
          var ap = arr.length ? wasmExports.lf2_vfs_alloc(arr.length) : 0;
          if (arr.length) {
            memU8().set(arr, ap);
            temps.push([ap, arr.length]);
          }
          callArgs.push(ap);
        } else if (t === 'boolean') {
          callArgs.push(v ? 1 : 0);
        } else {
          callArgs.push(v == null ? 0 : Number(v));
        }
      }
      var ret = fn.apply(null, callArgs);
      if (returnType === 'string') return utf8ToString(ret);
      if (returnType === 'boolean') return Boolean(ret);
      if (returnType === 'number') return ret;
      return undefined;
    } finally {
      for (var j = temps.length - 1; j >= 0; j--) {
        wasmExports.lf2_vfs_free(temps[j][0], temps[j][1]);
      }
    }
  }

  Module.ccall = ccall;
  Module.cwrap = function cwrap(name, returnType, argTypes) {
    return function () {
      return ccall(name, returnType, argTypes, arguments);
    };
  };

  // Goes back to the text that `__lf2ControlsSaved` got for the loaded edition. False if it is damaged.
  Module.restoreControls = function restoreControls(text) {
    return withTempBytes(enc.encode(text), function (ptr, len) {
      return Boolean(wasmExports.lf2_web_restore_controls(ptr, len));
    });
  };

  // Names the editions whose fighters play along from the next loading of an edition on, or none. Returns those that
  // will: all of them, or none if the engine does not know them all. Their data has to be under guest/<edition>/ by then.
  Module.setGuests = function setGuests(editions) {
    if (typeof wasmExports.lf2_web_set_guests !== 'function') return [];
    var name = function (list) {
      return withTempBytes(enc.encode(list.join(',')), function (ptr, len) {
        return wasmExports.lf2_web_set_guests(ptr, len);
      });
    };
    if (name(editions) === editions.length) return editions;
    name([]); // Or it would look for the files of those that it does know.
    return [];
  };

  // Whether the engine can look at files that other players give, and can tell a borrowed edition from one of the page's own.
  Module.canBorrow = function canBorrow() {
    return !!wasmExports && typeof wasmExports.lf2_web_check_file === 'function' && typeof wasmExports.lf2_web_set_borrowed === 'function';
  };

  // Says before each loading whether the files of the edition have come from other players. Those of its guests do not
  // count. An engine that does not know about it never gets such files.
  Module.setBorrowed = function setBorrowed(borrowed) {
    if (wasmExports.lf2_web_set_borrowed) wasmExports.lf2_web_set_borrowed(borrowed ? 1 : 0);
  };

  // What keeps the engine from opening a file that somebody has given: 0 if nothing does, see docs/loading.md. `path` is
  // that in the manifest, `size` the length there, and `bytes` an ArrayBuffer.
  Module.checkGiven = function checkGiven(path, bytes, size) {
    return withTempBytes(enc.encode(path), function (at, len) {
      return withTempBytes(new Uint8Array(bytes), function (ptr, count) {
        return wasmExports.lf2_web_check_file(at, len, ptr, count, size);
      });
    });
  };

  // The SHA-256 of an ArrayBuffer in hexadecimal digits, for pages where the browser does not compute it. Null if the
  // engine cannot either.
  Module.sha256 = function sha256(bytes) {
    if (!wasmExports || typeof wasmExports.lf2_web_sha256 !== 'function') return null;
    return withTempBytes(new Uint8Array(bytes), function (ptr, len) {
      return utf8ToString(wasmExports.lf2_web_sha256(ptr, len));
    });
  };

  // What the game needs when, see docs/loading.md. Paths are those of the manifests.
  Module.assetLayers = function assetLayers() {
    return JSON.parse(utf8ToString(wasmExports.lf2_web_asset_layers()));
  };

  Module.battleAssets = function battleAssets(ids, arena, stage, firstWave) {
    return withTempBytes(enc.encode(ids.join(',')), function (ptr, len) {
      return JSON.parse(utf8ToString(wasmExports.lf2_web_battle_assets(ptr, len, arena, stage, firstWave)));
    });
  };

  // Names the files that will come, so that a match waits for those it needs. Returns how many the engine waits for.
  Module.expectFiles = function expectFiles(paths) {
    return withTempBytes(enc.encode(paths.join('\n')), function (ptr, len) {
      return wasmExports.lf2_web_expect_files(ptr, len);
    });
  };

  Module.wantedFiles = function wantedFiles() {
    return JSON.parse(utf8ToString(wasmExports.lf2_web_wanted_files()));
  };

  // --- Stage-2 Lua Mod Evaluation & VFS Hot-Reload Bridge ---
  Module.evalLuaMod = function evalLuaMod(name, code) {
    if (!wasmExports || typeof wasmExports.lf2_web_eval_lua_mod !== 'function') {
      throw new Error('LF2 Lua runtime export is unavailable');
    }
    var nameBytes = enc.encode(String(name || 'mod.lua'));
    var codeBytes = enc.encode(String(code || ''));
    return withTempBytes(nameBytes, function (np, nl) {
      return withTempBytes(codeBytes, function (cp, cl) {
        return wasmExports.lf2_web_eval_lua_mod(np, nl, cp, cl);
      });
    });
  };

  Module.hotReloadVfs = function hotReloadVfs(path) {
    if (!wasmExports || typeof wasmExports.lf2_web_hot_reload_vfs !== 'function') {
      throw new Error('LF2 VFS hot-reload export is unavailable');
    }
    var pathBytes = enc.encode(normalizePath(path));
    return withTempBytes(pathBytes, function (pp, pl) {
      return wasmExports.lf2_web_hot_reload_vfs(pp, pl);
    });
  };

  // --- Stage-2 Content-Addressed Remote Pack Streaming (`IndexedDB lf2-cas-v1` + 4-Layer Rust Guard) ---
  function openCasDb() {
    if (!global.indexedDB || typeof global.indexedDB.open !== 'function') {
      return Promise.resolve(null);
    }
    return new Promise(function (resolve) {
      try {
        var req = global.indexedDB.open('lf2-cas-v1', 1);
        req.onupgradeneeded = function () {
          var db = req.result;
          if (!db.objectStoreNames.contains('blobs')) {
            db.createObjectStore('blobs');
          }
        };
        req.onsuccess = function () { resolve(req.result); };
        req.onerror = function () { resolve(null); };
      } catch (_) {
        resolve(null);
      }
    });
  }

  function casGet(db, sha) {
    if (!db) return Promise.resolve(null);
    return new Promise(function (resolve) {
      try {
        var tx = db.transaction('blobs', 'readonly');
        var req = tx.objectStore('blobs').get(sha);
        req.onsuccess = function () {
          var v = req.result;
          if (v instanceof Uint8Array) resolve(v);
          else if (v instanceof ArrayBuffer) resolve(new Uint8Array(v));
          else resolve(null);
        };
        req.onerror = function () { resolve(null); };
      } catch (_) {
        resolve(null);
      }
    });
  }

  function casPut(db, sha, bytes) {
    if (!db) return Promise.resolve();
    return new Promise(function (resolve) {
      try {
        var tx = db.transaction('blobs', 'readwrite');
        tx.objectStore('blobs').put(bytes, sha);
        tx.oncomplete = function () { resolve(); };
        tx.onerror = function () { resolve(); };
      } catch (_) {
        resolve();
      }
    });
  }

  Module.mountRemotePack = function mountRemotePack(manifestUrl) {
    if (!wasmExports ||
        typeof wasmExports.lf2_web_pack_begin !== 'function' ||
        typeof wasmExports.lf2_web_pack_push_blob !== 'function' ||
        typeof wasmExports.lf2_web_pack_commit !== 'function') {
      return Promise.reject(new Error('LF2 streaming pack exports are unavailable'));
    }
    var rawUrl = String(manifestUrl || '');
    var fullManifestUrl = /\.json(?:$|\?)/i.test(rawUrl)
      ? rawUrl
      : rawUrl.replace(/\/+$/, '') + '/pack.json';
    var baseUrl = fullManifestUrl.replace(/\/[^/?#]+(?:\?.*)?$/, '');

    return global.fetch(fullManifestUrl).then(function (resp) {
      if (!resp.ok) throw new Error('HTTP ' + resp.status + ' fetching ' + fullManifestUrl);
      return resp.arrayBuffer();
    }).then(function (buf) {
      var manifestBytes = new Uint8Array(buf);
      var manifest = JSON.parse(dec.decode(manifestBytes));
      var beginRc = withTempBytes(manifestBytes, function (mp, ml) {
        return wasmExports.lf2_web_pack_begin(mp, ml);
      });
      if (beginRc < 0) {
        throw new Error('Pack manifest rejected by Rust security guard (code ' + beginRc + ')');
      }

      var entries = Array.isArray(manifest.entries) ? manifest.entries : [];
      var uniqueShas = [];
      var seen = new Set();
      for (var i = 0; i < entries.length; i++) {
        var sha = String(entries[i].sha256 || '').toLowerCase();
        if (sha && !seen.has(sha)) {
          seen.add(sha);
          uniqueShas.push(sha);
        }
      }

      var stats = {
        packId: String(manifest.pack_id || ''),
        entries: entries.length,
        cacheHits: 0,
        networkFetches: 0
      };

      return openCasDb().then(function (db) {
        var chain = Promise.resolve();
        uniqueShas.forEach(function (sha) {
          chain = chain.then(function () {
            return casGet(db, sha).then(function (cached) {
              if (cached) {
                stats.cacheHits++;
                return cached;
              }
              var blobUrl = baseUrl + '/blobs/' + sha;
              return global.fetch(blobUrl).then(function (r) {
                if (!r.ok) throw new Error('HTTP ' + r.status + ' fetching blob ' + sha);
                return r.arrayBuffer();
              }).then(function (ab) {
                stats.networkFetches++;
                var bytes = new Uint8Array(ab);
                return casPut(db, sha, bytes).then(function () { return bytes; });
              });
            }).then(function (blobBytes) {
              var shaBytes = enc.encode(sha);
              var rc = withTempBytes(shaBytes, function (sp, sl) {
                return withTempBytes(blobBytes, function (dp, dl) {
                  return wasmExports.lf2_web_pack_push_blob(sp, sl, dp, dl);
                });
              });
              if (rc < 0) {
                throw new Error('Blob ' + sha + ' rejected by 4-layer Rust security sandbox');
              }
            });
          });
        });
        return chain.then(function () {
          var commitRc = wasmExports.lf2_web_pack_commit();
          if (commitRc < 0) {
            throw new Error('Pack commit failed (code ' + commitRc + ')');
          }
          return stats;
        });
      });
    });
  };

  // --- Stage-2 Sub-5ms GGPO Deterministic Rollback Bridge (WebRTC DataChannel / WebTransport) ---
  var rollbackOutboundSink = null;

  function flushRollbackOutbound() {
    if (!rollbackOutboundSink || !wasmExports || typeof wasmExports.lf2_web_rollback_pop_datagram !== 'function') {
      return;
    }
    for (var i = 0; i < 16; i++) {
      var pkt = Module.rollback.popDatagram();
      if (!pkt) break;
      try { rollbackOutboundSink(pkt); } catch (_) { break; }
    }
  }

  // A datagram from lf2_web_rollback_take_datagrams: the seat of the player whom it is for, then
  // what to send. Must match crates/lf2-wasm/src/lib.rs.
  var DATAGRAM_BYTES = 48;
  var ROLLBACK_PHASES = ['none', 'ready', 'running', 'over', 'desync'];

  function hasRoomRollback() {
    return Boolean(wasmExports) && typeof wasmExports.lf2_web_rollback_begin_room === 'function';
  }

  // Two pages that connect directly use begin, pushDatagram, popDatagram and the attach functions.
  // In a room the relay carries the datagrams and says when the match starts and ends. online.js
  // uses the functions from rules to outcome for that, see docs/online.md.
  Module.rollback = {
    // The version of the rules for a room, or 0 if this page cannot play by rollback. It changes
    // with the edition and with mods.
    rules: function () {
      return hasRoomRollback() ? wasmExports.lf2_web_rollback_rules() >>> 0 : 0;
    },
    // Sets the match up that the relay describes. False if this page cannot play it.
    beginRoom: function (opts) {
      if (!hasRoomRollback()) return false;
      var s = opts.slots;
      return Boolean(wasmExports.lf2_web_rollback_begin_room(
        opts.mode | 0, opts.map | 0, opts.difficulty | 0, opts.hp | 0, opts.seed >>> 0, opts.slot | 0,
        s[0] >>> 0, s[1] >>> 0, s[2] >>> 0, s[3] >>> 0, s[4] >>> 0, s[5] >>> 0, s[6] >>> 0, s[7] >>> 0
      ));
    },
    // The hash of frame 0, which all players have to agree on before the match starts.
    startHash: function () {
      return hasRoomRollback() ? wasmExports.lf2_web_rollback_start_hash() >>> 0 : 0;
    },
    start: function () {
      return hasRoomRollback() && Boolean(wasmExports.lf2_web_rollback_start());
    },
    // Runs the frames that are due at nowMs, on the clock of requestAnimationFrame, and draws
    // nothing. False if there is no match.
    advance: function (nowMs) {
      return hasRoomRollback() && Boolean(wasmExports.lf2_web_rollback_advance(nowMs));
    },
    // Takes a datagram that came from the player in seat `from`. False if it cannot be from there.
    receive: function (from, bytes) {
      if (!hasRoomRollback()) return false;
      return withTempBytes(bytes, function (ptr, len) {
        return wasmExports.lf2_web_rollback_receive(from >>> 0, ptr, len);
      }) === 1;
    },
    // What has to be sent now: [{ to: seat, data: Uint8Array }]. What the page does not fetch
    // before the next frame is replaced by newer datagrams.
    takeDatagrams: function () {
      var datagrams = [];
      if (!hasRoomRollback()) return datagrams;
      var record = 1 + DATAGRAM_BYTES;
      var cap = 16 * record;
      var ptr = wasmExports.lf2_vfs_alloc(cap);
      if (!ptr) return datagrams;
      try {
        for (var n = cap; n === cap;) {
          n = wasmExports.lf2_web_rollback_take_datagrams(ptr, cap);
          for (var at = ptr; at < ptr + n; at += record) {
            datagrams.push({ to: memU8()[at], data: memU8().slice(at + 1, at + record) });
          }
        }
      } finally {
        wasmExports.lf2_vfs_free(ptr, cap);
      }
      return datagrams;
    },
    // Lets go of all keys, for a page that loses the focus.
    clearInput: function () {
      if (hasRoomRollback()) wasmExports.lf2_web_rollback_clear_input();
    },
    phase: function () {
      return ROLLBACK_PHASES[hasRoomRollback() ? wasmExports.lf2_web_rollback_phase() : 0];
    },
    // { frame, hash, result } of the last match, or null. It stays after end().
    outcome: function () {
      if (!hasRoomRollback()) return null;
      return JSON.parse(utf8ToString(wasmExports.lf2_web_rollback_outcome_json()));
    },
    begin: function (opts) {
      if (!wasmExports || typeof wasmExports.lf2_web_rollback_begin !== 'function') {
        throw new Error('LF2 GGPO rollback exports are unavailable');
      }
      var o = opts || {};
      return Boolean(wasmExports.lf2_web_rollback_begin(
        (o.mode != null ? o.mode : 0) | 0,
        (o.map != null ? o.map : 99) | 0,
        (o.diff != null ? o.diff : 1) | 0,
        (o.seed != null ? o.seed : 0x1F2026) >>> 0,
        (o.localSlot != null ? o.localSlot : 0) | 0,
        (o.playerMask != null ? o.playerMask : 0x03) >>> 0
      ));
    },
    pushDatagram: function (data) {
      if (!wasmExports || typeof wasmExports.lf2_web_rollback_push_datagram !== 'function') return -1;
      var bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
      return withTempBytes(bytes, function (ptr, len) {
        return wasmExports.lf2_web_rollback_push_datagram(ptr, len);
      });
    },
    popDatagram: function () {
      if (!wasmExports || typeof wasmExports.lf2_web_rollback_pop_datagram !== 'function') return null;
      var cap = 128;
      var ptr = wasmExports.lf2_vfs_alloc(cap);
      if (!ptr) return null;
      try {
        var n = wasmExports.lf2_web_rollback_pop_datagram(ptr, cap);
        if (n <= 0) return null;
        return memU8().slice(ptr, ptr + n);
      } finally {
        wasmExports.lf2_vfs_free(ptr, cap);
      }
    },
    stats: function () {
      if (!wasmExports || typeof wasmExports.lf2_web_rollback_stats_json !== 'function') {
        return { active: false };
      }
      var ptr = wasmExports.lf2_web_rollback_stats_json();
      try { return JSON.parse(utf8ToString(ptr) || '{}'); } catch (_) { return { active: false }; }
    },
    end: function () {
      rollbackOutboundSink = null;
      if (wasmExports && typeof wasmExports.lf2_web_rollback_end === 'function') {
        wasmExports.lf2_web_rollback_end();
      }
    },
    attachDataChannel: function (dc) {
      if (!dc) return;
      dc.binaryType = 'arraybuffer';
      dc.onmessage = function (ev) {
        var payload = ev && ev.data;
        if (payload instanceof ArrayBuffer) {
          Module.rollback.pushDatagram(new Uint8Array(payload));
        } else if (ArrayBuffer.isView(payload)) {
          Module.rollback.pushDatagram(new Uint8Array(payload.buffer, payload.byteOffset, payload.byteLength));
        }
      };
      rollbackOutboundSink = function (pkt) {
        if (dc.readyState === 'open') dc.send(pkt);
      };
    },
    attachWebTransport: function (transport) {
      if (!transport || !transport.datagrams) return;
      var writer = transport.datagrams.writable && transport.datagrams.writable.getWriter
        ? transport.datagrams.writable.getWriter()
        : null;
      if (writer) {
        rollbackOutboundSink = function (pkt) {
          writer.write(pkt).catch(function () {});
        };
      }
      if (transport.datagrams.readable && transport.datagrams.readable.getReader) {
        var reader = transport.datagrams.readable.getReader();
        (function pump() {
          reader.read().then(function (res) {
            if (res.done) return;
            if (res.value) Module.rollback.pushDatagram(res.value);
            pump();
          }).catch(function () {});
        })();
      }
    }
  };

  // --- Low-Latency WebAudio Bridge ---
  //
  // Sound effects take the first of these paths that works, and drop to the next one on failure:
  //   worklet-wasm      a second instance of this Wasm mixes inside the AudioWorklet; the main
  //                     thread only sends voice commands, so it can stall without interrupting sound
  //   worklet-ring      the main thread mixes; the AudioWorklet plays from a ring buffer
  //   script-processor  the main thread mixes in ScriptProcessorNode callbacks
  // Add ?audio=ring or ?audio=script to the page URL to start further down the list.

  // Must match crates/lf2-audio/src/stream.rs (checked by its loader_constants_match test).
  var AUDIO_ABI = 2;
  var COMMAND_WORDS = 8;
  var OP_RESET = 0;
  var OP_LOAD_SAMPLE = 2;
  var OP_CLEAR_ITEM_SOUNDS = 3;
  var OP_PLAY = 4;
  var FIRST_FIXED_SOUND = 32768;

  var MIX_RATE = 44100;
  var MIX_MAX_FRAMES = 2048;

  // Runs inside AudioWorkletGlobalScope: it must not reference anything outside its argument.
  function workletMain(K) {
    const LOW_MIN = 640;
    const LOW_MAX = 6144;
    const RING_FRAMES = 8192;
    const CALM_SECONDS = 10;
    const UPLOADS_PER_QUANTUM = 2;

    class Lf2PcmProcessor extends AudioWorkletProcessor {
      constructor() {
        super();
        this.ring = new Float32Array(RING_FRAMES * 2);
        this.r = 0; this.w = 0; this.avail = 0; this.inflight = 0;
        this.low = LOW_MIN; this.calm = 0; this.primed = false; this.starved = false;
        this.underruns = 0;
        this.spare = [];

        this.engine = null; this.live = false;
        this.batches = []; this.uploads = [];
        this.port.onmessage = (ev) => this.onMessage(ev.data);
      }

      onMessage(msg) {
        if (msg.type === 'pcm') this.pushRing(msg);
        else if (msg.type === 'batch') { if (this.engine) this.batches.push(msg); }
        else if (msg.type === 'init') this.initEngine(msg);
        else if (msg.type === 'ring') this.dropEngine();
        else if (msg.type === 'stats') this.postStats();
      }

      postStats() {
        const ex = this.engine;
        this.port.postMessage({
          type: 'stats', live: this.live, underruns: this.underruns,
          lowWaterFrames: this.low, bufferedFrames: this.avail,
          activeVoices: ex ? ex.lf2_audio_rt_active() : 0,
          lateDropped: ex ? ex.lf2_audio_rt_late_dropped() : 0,
          engineBytes: ex ? ex.memory.buffer.byteLength : 0
        });
      }

      // --- worklet-wasm ---
      initEngine(msg) {
        if (this.engine) return;
        try {
          const module = msg.module || new WebAssembly.Module(msg.bytes);
          const imports = {};
          for (const im of WebAssembly.Module.imports(module)) {
            if (!imports[im.module]) imports[im.module] = {};
            if (im.kind === 'function') imports[im.module][im.name] = () => 0;
          }
          const ex = new WebAssembly.Instance(module, imports).exports;
          if (ex.lf2_audio_stream_abi() !== K.AUDIO_ABI) throw new Error('audio ABI mismatch');
          this.scratchLen = ex.lf2_audio_rt_scratch_len();
          this.scratchPtr = ex.lf2_audio_rt_scratch_ptr();
          ex.lf2_audio_rt_render(128);
          this.f32 = new Float32Array(ex.memory.buffer);
          this.engine = ex;
          this.port.postMessage({ type: 'ready' });
        } catch (err) {
          this.port.postMessage({ type: 'fail', stage: 'init', error: String(err) });
        }
      }

      dropEngine() {
        this.engine = null; this.live = false; this.f32 = null;
        this.batches.length = 0; this.uploads.length = 0;
        this.inflight = 0; this.primed = false; this.starved = false;
      }

      copyChunk(up) {
        const ex = this.engine;
        const n = Math.min(this.scratchLen, up.pcm.length - up.off);
        new Int16Array(ex.memory.buffer, this.scratchPtr, n).set(up.pcm.subarray(up.off, up.off + n));
        ex.lf2_audio_rt_sample_append(up.id, n);
        up.off += n;
        if (up.off >= up.pcm.length) this.uploads.splice(this.uploads.indexOf(up), 1);
      }

      beginUpload(id, rate, channels, pcm) {
        this.uploads = this.uploads.filter((u) => u.id !== id);
        const playing = this.engine.lf2_audio_rt_sample_begin(id, rate, channels, pcm.length);
        const up = { id, pcm, off: 0, valuesPerFrame: (rate * channels) / K.MIX_RATE };
        this.uploads.push(up);
        while (playing && up.off < pcm.length) this.copyChunk(up);
      }

      // Large samples keep loading while they play: a chunk holds at least 0.7 s and each quantum
      // copies two. `cursor` counts 44.1 kHz frames, the PCM keeps the rate of its file.
      prepareVoice(id, cursor) {
        const up = this.uploads.find((u) => u.id === id);
        if (!up) return;
        do { this.copyChunk(up); } while (up.off < up.pcm.length && up.off <= (cursor + K.MIX_RATE / 2) * up.valuesPerFrame);
        const at = this.uploads.indexOf(up);
        if (at > 0) { this.uploads.splice(at, 1); this.uploads.unshift(up); }
      }

      applyBatch(batch) {
        const ex = this.engine, w = batch.words;
        const late = Math.max(0, Date.now() - batch.time);
        let nextPcm = 0;
        for (let i = 0; i < w.length; i += K.COMMAND_WORDS) {
          const op = w[i];
          if (op === K.OP_LOAD_SAMPLE) {
            const pcm = batch.pcm[nextPcm++];
            if (pcm) this.beginUpload(w[i + 1], w[i + 2], w[i + 3], pcm);
            continue;
          }
          if (op === K.OP_PLAY) this.prepareVoice(w[i + 1], w[i + 7]);
          else if (op === K.OP_CLEAR_ITEM_SOUNDS) this.uploads = this.uploads.filter((u) => u.id >= K.FIRST_FIXED_SOUND);
          else if (op === K.OP_RESET) this.uploads = [];
          ex.lf2_audio_rt_command(op, w[i + 1], w[i + 2], w[i + 3], w[i + 4], w[i + 5], w[i + 6], w[i + 7], late);
        }
      }

      renderEngine(L, R, n) {
        while (this.batches.length) this.applyBatch(this.batches.shift());
        for (let i = 0; i < UPLOADS_PER_QUANTUM && this.uploads.length; i++) this.copyChunk(this.uploads[0]);
        const ex = this.engine;
        let o = ex.lf2_audio_rt_render(n) >> 2;
        if (this.f32.buffer !== ex.memory.buffer) this.f32 = new Float32Array(ex.memory.buffer);
        const f32 = this.f32;
        for (let i = 0; i < n; i++) { L[i] = f32[o++]; R[i] = f32[o++]; }
      }

      // --- worklet-ring ---
      pushRing(msg) {
        const chunk = msg.data;
        this.inflight = Math.max(0, this.inflight - msg.asked);
        for (let i = 0; i < msg.frames; i++) {
          if (this.avail >= RING_FRAMES) { this.r = (this.r + 1) % RING_FRAMES; this.avail--; }
          const o = this.w * 2;
          this.ring[o] = chunk[i * 2];
          this.ring[o + 1] = chunk[i * 2 + 1];
          this.w = (this.w + 1) % RING_FRAMES;
          this.avail++;
        }
        this.spare.push(chunk.buffer);
      }

      pullRing(L, R, n) {
        const got = Math.min(n, this.avail);
        for (let i = 0; i < got; i++) {
          const o = this.r * 2;
          L[i] = this.ring[o]; R[i] = this.ring[o + 1];
          this.r = (this.r + 1) % RING_FRAMES;
        }
        this.avail -= got;
        for (let i = got; i < n; i++) { L[i] = 0; R[i] = 0; }
        return got;
      }

      // Every stall doubles the target depth; ten calm seconds give a quarter of it back.
      adaptRing(got, n) {
        if (got === n) {
          this.primed = true; this.starved = false;
          this.calm += n;
          if (this.calm >= CALM_SECONDS * sampleRate) {
            this.calm = 0;
            this.low = Math.max(LOW_MIN, (this.low * 3) >> 2);
          }
        } else if (this.primed && !this.starved) {
          this.starved = true; this.calm = 0; this.underruns++;
          this.low = Math.min(LOW_MAX, this.low * 2);
        }
      }

      requestRing() {
        const want = this.low - this.avail - this.inflight;
        if (want <= 0) return;
        const frames = Math.min(K.MIX_MAX_FRAMES, Math.max(256, Math.ceil(want / 128) * 128));
        this.inflight += frames;
        const buf = this.spare.pop();
        this.port.postMessage({ type: 'need', frames, buf }, buf ? [buf] : []);
      }

      process(_inputs, outputs) {
        const out = outputs[0];
        if (!out || !out.length) return true;
        const L = out[0], R = out[1] || out[0], n = L.length;
        const handover = this.batches.length > 0;
        // The first batch is a snapshot taken right after the last chunk that was mixed for the ring.
        if (!this.live && handover && this.avail === 0) this.live = true;
        if (this.live) {
          try {
            this.renderEngine(L, R, n);
            return true;
          } catch (err) {
            this.dropEngine();
            this.port.postMessage({ type: 'fail', stage: 'render', error: String(err) });
          }
        }
        const got = this.pullRing(L, R, n);
        if (!handover) {
          this.adaptRing(got, n);
          this.requestRing();
        }
        return true;
      }
    }
    registerProcessor('lf2-pcm-worklet', Lf2PcmProcessor);
  }

  var audioCtx = null;
  var audioInitStarted = false;
  var audioNode = null;
  var wasmModule = null;
  var streamNode = null;     // The worklet node that mixes by itself, if any.
  var streamClock = 0;       // audioCtx.currentTime up to which the page instance has followed it.
  var audioLiveAt = 0;       // Last time an AudioContext was seen running, in performance.now() ms.
  var audioStatus = { path: 'none', reason: '', stats: null };

  function audioPathLimit() {
    var m = /[?&]audio=(ring|script)\b/.exec((global.location && global.location.search) || '');
    return m ? m[1] : '';
  }

  function setAudioPath(path, reason) {
    audioStatus.path = path;
    audioStatus.reason = reason || '';
    audioStatus.stats = null;
    if (global.console && typeof global.console.info === 'function') {
      global.console.info('[LF2 audio] ' + path + (reason ? ' (' + reason + ')' : ''));
    }
  }

  // Returns the path in use. Worklet counters are those of the previous call.
  Module.audioStatus = function () {
    if (audioNode && audioNode.port) audioNode.port.postMessage({ type: 'stats' });
    return { path: audioStatus.path, reason: audioStatus.reason, stats: audioStatus.stats };
  };

  // Main-thread mixing, shared by both fallbacks. The view is only valid until the next Wasm call.
  var mixView = null;

  function mixFromWasm(frames) {
    if (!wasmExports || typeof wasmExports.lf2_audio_mix_f32 !== 'function' ||
        typeof wasmExports.lf2_audio_buf_ptr !== 'function') {
      return 0;
    }
    var mixed = wasmExports.lf2_audio_mix_f32(frames);
    var count = (typeof mixed === 'number' && mixed > 0) ? mixed : frames;
    var ptr = wasmExports.lf2_audio_buf_ptr();
    if (!ptr) return 0;
    var buffer = wasmExports.memory.buffer;
    if (!mixView || mixView.buffer !== buffer || mixView.byteOffset !== ptr || mixView.length < count * 2) {
      mixView = new Float32Array(buffer, ptr, count * 2);
    }
    return count;
  }

  function answerRing(node, msg) {
    var bytes = MIX_MAX_FRAMES * 8;
    var data = msg.buf && msg.buf.byteLength === bytes ? new Float32Array(msg.buf) : new Float32Array(bytes / 4);
    var count = mixFromWasm(msg.frames);
    if (count > 0) {
      data.set(mixView.subarray(0, count * 2));
    } else {
      count = msg.frames;
      data.fill(0, 0, count * 2);
    }
    node.port.postMessage({ type: 'pcm', asked: msg.frames, frames: count, data: data }, [data.buffer]);
  }

  function installScriptProcessorFallback(ctx, reason, frames) {
    if (typeof ctx.createScriptProcessor !== 'function') return;
    var size = frames || 256;
    var sp = ctx.createScriptProcessor(size, 0, 2);
    var due = 0;
    var calm = 0;
    sp.onaudioprocess = function (ev) {
      if (audioNode !== sp) return;
      var outL = ev.outputBuffer.getChannelData(0);
      var outR = ev.outputBuffer.numberOfChannels > 1 ? ev.outputBuffer.getChannelData(1) : outL;
      var n = outL.length;
      var lim = Math.min(n, mixFromWasm(n));
      for (var i = 0; i < lim; i++) {
        outL[i] = mixView[i * 2];
        outR[i] = mixView[i * 2 + 1];
      }
      for (var k = lim; k < n; k++) {
        outL[k] = 0;
        outR[k] = 0;
      }
      // Skipped callbacks show up as a jump in playbackTime: trade latency for a larger buffer.
      if (typeof ev.playbackTime !== 'number') return;
      var span = n / ctx.sampleRate;
      var skipped = due > 0 && ev.playbackTime - due > span / 2;
      due = ev.playbackTime + span;
      calm = skipped ? 0 : calm + span;
      var next = skipped ? Math.min(MIX_MAX_FRAMES, size * 2) : calm > 10 ? Math.max(256, size / 2) : size;
      if (next !== size) {
        sp.disconnect();
        installScriptProcessorFallback(ctx, 'buffer ' + next, next);
      }
    };
    audioNode = sp;
    sp.connect(ctx.destination);
    setAudioPath('script-processor', reason);
  }

  // Hands the voice commands (and any new PCM) recorded since the last call to the audio thread.
  function pumpAudioStream() {
    if (!streamNode) return;
    var ex = wasmExports;
    try {
      var played = Math.floor((audioCtx.currentTime - streamClock) * audioCtx.sampleRate);
      if (played > 0) {
        streamClock += played / audioCtx.sampleRate;
        ex.lf2_audio_stream_advance(played);
      }
      var len = ex.lf2_audio_stream_drain();
      if (len <= 0) return;
      var words = new Int32Array(ex.memory.buffer, ex.lf2_audio_stream_ptr(), len).slice();
      var pcm = [];
      var transfer = [words.buffer];
      for (var i = 0; i < len; i += COMMAND_WORDS) {
        if (words[i] !== OP_LOAD_SAMPLE) continue;
        var id = words[i + 1];
        var count = ex.lf2_audio_stream_sample_len(id);
        if (count <= 0) { pcm.push(null); continue; }
        var copy = new Int16Array(ex.memory.buffer, ex.lf2_audio_stream_sample_ptr(id), count).slice();
        ex.lf2_audio_stream_sample_release(id);
        pcm.push(copy);
        transfer.push(copy.buffer);
      }
      streamNode.port.postMessage({ type: 'batch', time: Date.now(), words: words, pcm: pcm }, transfer);
    } catch (err) {
      stopStream(String(err));
    }
  }

  function startStream(node, reason) {
    wasmExports.lf2_audio_stream_begin();
    streamNode = node;
    streamClock = audioCtx.currentTime;
    setAudioPath('worklet-wasm', reason);
    pumpAudioStream();
  }

  function stopStream(reason) {
    if (!streamNode) return;
    var node = streamNode;
    streamNode = null;
    try { node.port.postMessage({ type: 'ring' }); } catch (_) {}
    wasmExports.lf2_audio_stream_end();
    setAudioPath('worklet-ring', reason);
  }

  // Offers the audio thread its own Wasm instance. Some browsers silently drop a compiled module
  // sent to a worklet, so an unanswered offer is repeated with the raw bytes.
  function offerEngine(node) {
    var ex = wasmExports;
    if (audioPathLimit()) {
      setAudioPath('worklet-ring', 'requested by URL');
      return;
    }
    if (!ex || typeof ex.lf2_audio_stream_abi !== 'function' || ex.lf2_audio_stream_abi() !== AUDIO_ABI) {
      setAudioPath('worklet-ring', 'this Wasm has no matching audio-thread mixer');
      return;
    }
    var offers = [
      wasmModule && function () { node.port.postMessage({ type: 'init', module: wasmModule }); },
      function () {
        return fetchWasmBytes().then(function (bytes) {
          node.port.postMessage({ type: 'init', bytes: bytes }, [bytes]);
        });
      }
    ].filter(Boolean);
    var timer = 0;

    function wait(ms) {
      if (typeof global.setTimeout !== 'function') return;
      global.clearTimeout(timer);
      timer = global.setTimeout(function () {
        if (audioNode !== node || streamNode === node) return;
        if (node.context && node.context.state !== 'running') wait(ms);
        else next('no answer from the worklet');
      }, ms);
    }

    function next(reason) {
      if (typeof global.clearTimeout === 'function') global.clearTimeout(timer);
      if (audioNode !== node) return;
      if (reason) audioStatus.reason = reason;
      var offer = offers.shift();
      if (!offer) {
        setAudioPath('worklet-ring', reason);
        return;
      }
      wait(2000);
      try {
        var pending = offer();
        if (pending) pending.catch(function (err) { next(String(err)); });
      } catch (err) {
        next(String(err));
      }
    }

    node.lf2OfferFailed = next;
    next('');
  }

  function attachWorklet(ctx) {
    var node = new global.AudioWorkletNode(ctx, 'lf2-pcm-worklet', {
      numberOfInputs: 0,
      numberOfOutputs: 1,
      outputChannelCount: [2]
    });
    node.port.onmessage = function (ev) {
      var msg = ev.data || {};
      if (audioNode !== node) return;
      if (msg.type === 'need') {
        if (streamNode !== node) answerRing(node, msg);
      } else if (msg.type === 'ready') {
        if (streamNode !== node) startStream(node);
      } else if (msg.type === 'fail') {
        if (msg.stage === 'init') node.lf2OfferFailed(msg.error);
        else stopStream(msg.error);
      } else if (msg.type === 'stats') {
        audioStatus.stats = msg;
      }
    };
    node.onprocessorerror = function () {
      if (audioNode !== node) return;
      stopStream('worklet processor failed');
      node.disconnect();
      installScriptProcessorFallback(ctx, 'worklet processor failed');
    };
    audioNode = node;
    node.connect(ctx.destination);
    audioStatus.path = 'worklet-ring';
    offerEngine(node);
  }

  function ensureAudioStarted() {
    var AC = global.AudioContext || global.webkitAudioContext;
    if (!AC) return null;
    if (!audioCtx || audioCtx.state === 'closed') {
      stopStream('audio context closed');
      try {
        audioCtx = new AC({ sampleRate: MIX_RATE, latencyHint: 'interactive' });
      } catch (_) {
        audioCtx = new AC();
      }
      Module.audioContext = audioCtx;
      Module.SDL2 = { audioContext: audioCtx };
      audioInitStarted = false;
      audioNode = null;
    }
    if (audioCtx.state !== 'running') skipUnheardSounds();
    if (audioCtx.state === 'suspended' && typeof audioCtx.resume === 'function') {
      try { audioCtx.resume().catch(function () {}); } catch (_) {}
    }
    if (audioInitStarted) return audioCtx;
    audioInitStarted = true;

    var ctx = audioCtx;
    var canWorklet = !!(ctx.audioWorklet && typeof ctx.audioWorklet.addModule === 'function' &&
      typeof global.AudioWorkletNode === 'function' && typeof global.Blob === 'function' &&
      global.URL && typeof global.URL.createObjectURL === 'function');

    if (canWorklet && audioPathLimit() !== 'script') {
      var constants = {
        AUDIO_ABI: AUDIO_ABI, COMMAND_WORDS: COMMAND_WORDS, OP_RESET: OP_RESET,
        OP_LOAD_SAMPLE: OP_LOAD_SAMPLE, OP_CLEAR_ITEM_SOUNDS: OP_CLEAR_ITEM_SOUNDS, OP_PLAY: OP_PLAY,
        FIRST_FIXED_SOUND: FIRST_FIXED_SOUND, MIX_RATE: MIX_RATE, MIX_MAX_FRAMES: MIX_MAX_FRAMES
      };
      var source = '(' + workletMain + ')(' + JSON.stringify(constants) + ');';
      var blobUrl = '';
      try {
        blobUrl = global.URL.createObjectURL(new global.Blob([source], { type: 'application/javascript' }));
      } catch (err) {
        installScriptProcessorFallback(ctx, String(err));
        return ctx;
      }
      ctx.audioWorklet.addModule(blobUrl).then(function () {
        try { global.URL.revokeObjectURL(blobUrl); } catch (_) {}
        if (ctx.state !== 'closed') attachWorklet(ctx);
      }).catch(function (err) {
        try { global.URL.revokeObjectURL(blobUrl); } catch (_) {}
        if (ctx.state !== 'closed' && !audioNode) installScriptProcessorFallback(ctx, String(err));
      });
    } else {
      installScriptProcessorFallback(ctx, canWorklet ? 'requested by URL' : 'AudioWorklet unavailable');
    }
    return ctx;
  }

  // Sounds triggered while no audio device was running must not all start with the first gesture.
  // The audio thread expires late commands by itself, so this only concerns main-thread mixing.
  function skipUnheardSounds() {
    var now = global.performance.now();
    var idle = now - audioLiveAt;
    if (streamNode || idle < 1000 || !wasmExports || typeof wasmExports.lf2_audio_skip !== 'function') return;
    audioLiveAt = now;
    wasmExports.lf2_audio_skip(Math.min(idle * MIX_RATE / 1000, 1e9));
  }

  function noteAudioRunning() {
    if (audioCtx && audioCtx.state === 'running') audioLiveAt = global.performance.now();
  }

  // --- Presentation ---
  // 'gpu-compose' draws the picture on the GPU and enlarges it in a shader. 'gpu-scale' uploads the
  // picture of the software rasterizer instead. 'canvas2d' hands that one to the browser, which blurs
  // it when the page shows it larger. All three show the same game pixels. Whatever fails moves the
  // game on to the next path without stopping it.
  //
  // Modes: 'auto' picks the first path that works, 'scale' skips drawing on the GPU, 'cpu' skips both.
  var RENDER_MODES = ['auto', 'scale', 'cpu'];
  // After this many lost contexts the GPU is considered unreliable until the player asks again.
  var MAX_CONTEXT_LOSSES = 3;
  // Output pixels per game pixel are rarely a whole number. Every output pixel shows the game pixel
  // below it, and only the ones on a border between two game pixels mix both.
  var FULL_SCREEN_VS = [
    '#version 300 es',
    'void main() {',
    '  vec2 corner = vec2(gl_VertexID & 1, gl_VertexID >> 1);',
    '  gl_Position = vec4(corner * 4.0 - 1.0, 0.0, 1.0);',
    '}'
  ].join('\n');
  var SCALE_FS = [
    '#version 300 es',
    'precision highp float;',
    'uniform sampler2D u_picture;',
    'uniform vec2 u_size;',
    'uniform vec2 u_output;',
    'out vec4 color;',
    'void main() {',
    '  vec2 scale = u_output / u_size;',
    '  vec2 at = vec2(gl_FragCoord.x, u_output.y - gl_FragCoord.y) / scale;',
    '  vec2 sharp = max(scale, 1.0);',
    '  vec2 inside = 0.5 - 0.5 / sharp;',
    '  vec2 off = fract(at) - 0.5;',
    '  vec2 texel = floor(at) + 0.5 + (off - clamp(off, -inside, inside)) * sharp;',
    '  color = vec4(texture(u_picture, texel / u_size).rgb, 1.0);',
    '}'
  ].join('\n');

  // Starts compiling. `linked` waits for the result and throws if there is an error.
  function startProgram(gl, fragmentSource) {
    var program = gl.createProgram();
    var shaders = [[gl.VERTEX_SHADER, FULL_SCREEN_VS], [gl.FRAGMENT_SHADER, fragmentSource]].map(function (part) {
      var shader = gl.createShader(part[0]);
      gl.shaderSource(shader, part[1]);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
      return shader;
    });
    gl.linkProgram(program);
    var parallel = gl.getExtension('KHR_parallel_shader_compile');
    return {
      done: function () {
        return !parallel || !!gl.getProgramParameter(program, parallel.COMPLETION_STATUS_KHR);
      },
      linked: function () {
        if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
          var log = shaders.map(function (shader) { return gl.getShaderInfoLog(shader); }).join('') ||
            gl.getProgramInfoLog(program) || 'GPU context lost';
          throw new Error('shader: ' + log);
        }
        return program;
      }
    };
  }

  function framebufferFor(gl, texture) {
    var framebuffer = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
    return framebuffer;
  }

  // `picture(width, height)` makes a texture that `draw` puts, first row on top, on the whole current
  // framebuffer.
  function createScaler(gl) {
    var program = startProgram(gl, SCALE_FS).linked();
    var sizeAt = gl.getUniformLocation(program, 'u_size');
    var outputAt = gl.getUniformLocation(program, 'u_output');

    return {
      picture: function (width, height) {
        var texture = gl.createTexture();
        gl.bindTexture(gl.TEXTURE_2D, texture);
        gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, width, height);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
        return {
          texture: texture,
          upload: function (pixels) {
            gl.bindTexture(gl.TEXTURE_2D, texture);
            gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
          },
          draw: function (outWidth, outHeight) {
            // At a whole-number scale nothing is mixed, so leave no rounding to the texture filter.
            var whole = outWidth % width === 0 && outHeight % height === 0;
            var filter = whole ? gl.NEAREST : gl.LINEAR;
            gl.useProgram(program);
            gl.uniform2f(sizeAt, width, height);
            gl.uniform2f(outputAt, outWidth, outHeight);
            gl.bindTexture(gl.TEXTURE_2D, texture);
            gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter);
            gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, filter);
            gl.viewport(0, 0, outWidth, outHeight);
            gl.drawArrays(gl.TRIANGLES, 0, 3);
          }
        };
      }
    };
  }

  // Enlarges a small pattern into an off-screen buffer and reads it back. Throws if any pixel differs.
  function checkScaler(gl, scaler) {
    var W = 13, H = 7, SCALE = 3, OUT_W = W * SCALE, OUT_H = H * SCALE;
    var pattern = new Uint8Array(W * H * 4);
    for (var i = 0; i < pattern.length; i++) pattern[i] = i % 4 === 3 ? 255 : (i * 73 + (i >> 3) * 31) & 255;
    var source = scaler.picture(W, H);
    var target = scaler.picture(OUT_W, OUT_H);
    source.upload(pattern);
    var framebuffer = framebufferFor(gl, target.texture);
    source.draw(OUT_W, OUT_H);
    var got = new Uint8Array(OUT_W * OUT_H * 4);
    gl.readPixels(0, 0, OUT_W, OUT_H, gl.RGBA, gl.UNSIGNED_BYTE, got);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.deleteFramebuffer(framebuffer);
    gl.deleteTexture(source.texture);
    gl.deleteTexture(target.texture);
    var error = gl.getError();
    if (error) throw new Error('self-check: GL error ' + error);
    for (var y = 0; y < OUT_H; y++) {
      for (var x = 0; x < OUT_W; x++) {
        // The bottom row comes first in what readPixels returns.
        var from = ((H - 1 - Math.floor(y / SCALE)) * W + Math.floor(x / SCALE)) * 4;
        for (var c = 0; c < 4; c++) {
          if (got[(y * OUT_W + x) * 4 + c] !== pattern[from + c]) throw new Error('self-check: wrong pixel');
        }
      }
    }
  }

  // Draws pictures from the lists that Wasm prepares. Their layout, the shader and the test picture all
  // come from the same Wasm (crates/lf2-render/src/compose.rs), so only the sizes are repeated here.
  var GPU_ABI = 1;
  var ATLAS_SIZE = 2048, ATLAS_LAYERS = 4;
  var QUAD_COLUMNS = 256, QUAD_ROWS = 256;
  var WORD_COLUMNS = 1024, WORD_ROWS = 512;
  var GPU_EXPORTS = ['shader', 'set_enabled', 'self_test', 'picture', 'next_page', 'status_json'];

  // Why the loaded Wasm cannot prepare pictures for this loader.
  function gpuDrawingMissing() {
    var complete = GPU_EXPORTS.every(function (name) {
      return typeof wasmExports['lf2_gpu_' + name] === 'function';
    });
    if (!complete || typeof wasmExports.lf2_gpu_abi !== 'function') return 'engine without GPU drawing';
    return wasmExports.lf2_gpu_abi() === GPU_ABI ? '' : 'engine and page are different versions';
  }

  // `target` is the picture that receives what `draw` does.
  function createComposer(gl, target) {
    var building = startProgram(gl, utf8ToString(wasmExports.lf2_gpu_shader()));
    var program, framebuffer, atlas, quads, words;

    function dataTexture(unit, kind) {
      var texture = gl.createTexture();
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.bindTexture(kind, texture);
      [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER].forEach(function (filter) {
        gl.texParameteri(kind, filter, gl.NEAREST);
      });
      return texture;
    }
    function wasmWords(ptr, count) {
      return new Uint32Array(wasmExports.memory.buffer, ptr, count);
    }
    function uploadRows(unit, texture, columns, rows, format, ptr, perTexel) {
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.bindTexture(gl.TEXTURE_2D, texture);
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, columns, rows, format, gl.UNSIGNED_INT,
        wasmWords(ptr, columns * rows * perTexel));
    }
    // Returns false if this picture has to come from the software rasterizer.
    function draw() {
      var ptr = wasmExports.lf2_gpu_picture();
      if (!ptr) return false;
      var lists = wasmWords(ptr, 4).slice();
      gl.activeTexture(gl.TEXTURE1);
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, atlas);
      while ((ptr = wasmExports.lf2_gpu_next_page())) {
        var page = wasmWords(ptr, 6);
        gl.texSubImage3D(gl.TEXTURE_2D_ARRAY, 0, page[1], page[2], page[0], page[3], page[4], 1,
          gl.RGBA_INTEGER, gl.UNSIGNED_BYTE,
          new Uint8Array(wasmExports.memory.buffer, page[5], page[3] * page[4] * 4));
      }
      uploadRows(2, quads, QUAD_COLUMNS, lists[1], gl.RGBA_INTEGER, lists[0], 4);
      uploadRows(3, words, WORD_COLUMNS, lists[3], gl.RED_INTEGER, lists[2], 1);
      gl.activeTexture(gl.TEXTURE0);
      gl.useProgram(program);
      gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer);
      gl.viewport(0, 0, FB_W, FB_H);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      return true;
    }

    // Reads the last picture back and compares it with one in Wasm memory. Stalls the GPU.
    function wrongPixels(expected) {
      var got = new Uint32Array(FB_W * FB_H);
      gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer);
      gl.readPixels(0, 0, FB_W, FB_H, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(got.buffer));
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      var want = wasmWords(expected, got.length);
      var wrong = 0;
      for (var i = 0; i < got.length; i++) if (got[i] !== want[i]) wrong++;
      return wrong;
    }

    return {
      compiled: building.done,
      // Finishes the setup and draws the test picture. Throws if any pixel is wrong.
      prepare: function () {
        program = building.linked();
        gl.useProgram(program);
        ['u_atlas', 'u_quads', 'u_words'].forEach(function (name, i) {
          gl.uniform1i(gl.getUniformLocation(program, name), i + 1);
        });
        atlas = dataTexture(1, gl.TEXTURE_2D_ARRAY);
        gl.texStorage3D(gl.TEXTURE_2D_ARRAY, 1, gl.RGBA8UI, ATLAS_SIZE, ATLAS_SIZE, ATLAS_LAYERS);
        quads = dataTexture(2, gl.TEXTURE_2D);
        gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA32UI, QUAD_COLUMNS, QUAD_ROWS);
        words = dataTexture(3, gl.TEXTURE_2D);
        gl.texStorage2D(gl.TEXTURE_2D, 1, gl.R32UI, WORD_COLUMNS, WORD_ROWS);
        gl.activeTexture(gl.TEXTURE0);
        framebuffer = framebufferFor(gl, target.texture);
        var error = gl.getError();
        if (error) throw new Error('GL error ' + error);

        var expected = wasmExports.lf2_gpu_self_test();
        if (!draw()) throw new Error('self-check: no picture');
        var wrong = wrongPixels(expected);
        error = gl.getError();
        if (error) throw new Error('self-check: GL error ' + error);
        if (wrong) throw new Error('self-check: ' + wrong + ' wrong pixels');
      },
      draw: draw,
      wrongPixels: wrongPixels
    };
  }

  // WebGL implementations that run on the CPU, which is slower than not using them. Chrome hands them
  // out in spite of `failIfMajorPerformanceCaveat`.
  var SOFTWARE_GPU = /swiftshader|llvmpipe|softpipe|basic render|software/i;

  // Lays a canvas with the resolution of the screen exactly over `host`, which keeps the layout, the
  // focus and the input. A canvas never changes its kind of context, so `host` stays free for 2D.
  // `events` receives `lost()`, `restored(error)` and, when `path` or `reason` changed, `changed()`.
  // Throws if WebGL2 cannot be used.
  function createGpuPresenter(host, events) {
    var doc = global.document;
    if (!doc || typeof doc.createElement !== 'function' || !host.parentNode ||
        typeof global.ResizeObserver !== 'function') {
      throw new Error('this page cannot stack canvases');
    }
    var layer = doc.createElement('canvas');
    var gl = layer.getContext('webgl2', {
      alpha: false, antialias: false, depth: false, stencil: false, failIfMajorPerformanceCaveat: true
    });
    if (!gl) throw new Error('WebGL2 unavailable');
    var info = gl.getExtension('WEBGL_debug_renderer_info');
    gpuName = String(gl.getParameter(info ? info.UNMASKED_RENDERER_WEBGL : gl.RENDERER));

    // Pictures of the software rasterizer and of the composer, and which one is on the screen.
    var uploaded = null, composed = null, shown = null;
    var composer = null;
    var visible = false;
    var limit = gl.getParameter(gl.MAX_RENDERBUFFER_SIZE);
    var self = { path: 'gpu-scale', reason: '' };

    function build() {
      var scaler = createScaler(gl);
      checkScaler(gl, scaler);
      uploaded = shown = scaler.picture(FB_W, FB_H);
      composed = scaler.picture(FB_W, FB_H);
    }
    // Without a composer the software rasterizer draws again.
    function stopComposing(reason) {
      if (composer) wasmExports.lf2_gpu_set_enabled(0);
      composer = null;
      self.path = 'gpu-scale';
      self.reason = reason;
    }
    // Moves on from the uploaded pictures as soon as the shader is compiled.
    function advanceComposer() {
      if (self.path === 'gpu-compose' || self.reason || !visible) return;
      try {
        if (!composer) {
          var missing = gpuDrawingMissing();
          if (missing) throw new Error(missing);
          composer = createComposer(gl, composed);
        }
        if (!composer.compiled()) return;
        composer.prepare();
      } catch (err) {
        stopComposing(messageOf(err));
        events.changed();
        return;
      }
      wasmExports.lf2_gpu_set_enabled(1);
      self.path = 'gpu-compose';
      events.changed();
    }
    function redraw() {
      if (shown) shown.draw(layer.width, layer.height);
    }
    function resize(width, height) {
      var shrink = Math.min(1, limit / Math.max(width, height, 1));
      width = Math.round(width * shrink);
      height = Math.round(height * shrink);
      if (!width || !height || (width === layer.width && height === layer.height)) return;
      layer.width = width;
      layer.height = height;
      redraw();
    }
    function place() {
      var frame = layer.offsetParent;
      if (!frame) return;
      var at = host.getBoundingClientRect();
      var from = frame.getBoundingClientRect();
      layer.style.left = (at.left - from.left - frame.clientLeft) + 'px';
      layer.style.top = (at.top - from.top - frame.clientTop) + 'px';
      layer.style.width = at.width + 'px';
      layer.style.height = at.height + 'px';
    }

    try {
      if (SOFTWARE_GPU.test(gpuName)) throw new Error('WebGL2 without a graphics card');
      build();
    } catch (err) {
      var lose = gl.getExtension('WEBGL_lose_context');
      if (lose) lose.loseContext();
      throw err;
    }

    layer.setAttribute('aria-hidden', 'true');
    layer.style.cssText = 'position:absolute;display:block;max-width:none;max-height:none;pointer-events:none;';
    host.parentNode.insertBefore(layer, host.nextSibling);
    place();
    var ratio = global.devicePixelRatio || 1;
    var rect = host.getBoundingClientRect();
    resize(Math.round(rect.width * ratio), Math.round(rect.height * ratio));

    var placeObserver = new global.ResizeObserver(place);
    placeObserver.observe(host);
    placeObserver.observe(host.parentNode);
    var sizeObserver = new global.ResizeObserver(function (entries) {
      var entry = entries[entries.length - 1];
      var exact = entry.devicePixelContentBoxSize && entry.devicePixelContentBoxSize[0];
      var ratio = global.devicePixelRatio || 1;
      if (exact) resize(exact.inlineSize, exact.blockSize);
      else resize(Math.round(entry.contentRect.width * ratio), Math.round(entry.contentRect.height * ratio));
    });
    try {
      sizeObserver.observe(layer, { box: 'device-pixel-content-box' });
    } catch (_) {
      sizeObserver.observe(layer);
    }

    layer.addEventListener('webglcontextlost', function (e) {
      e.preventDefault();
      uploaded = composed = shown = null;
      stopComposing('');
      events.lost();
    }, false);
    layer.addEventListener('webglcontextrestored', function () {
      var error = null;
      try { build(); } catch (err) { error = err; }
      events.restored(error);
    }, false);

    self.ready = function () { return uploaded !== null; };
    self.size = function () { return [layer.width, layer.height]; };
    self.show = function (compose) {
      visible = true;
      layer.style.display = 'block';
      place();
      if (!compose) stopComposing('chosen by the player');
      else if (!composer) self.reason = '';
    };
    self.hide = function () {
      visible = false;
      layer.style.display = 'none';
      stopComposing('');
    };
    self.wrongPixels = function () {
      return shown === composed && composed ? composer.wrongPixels(wasmExports.lf2_frame_rgba_ptr()) : null;
    };
    self.present = function () {
      advanceComposer();
      shown = uploaded;
      if (self.path === 'gpu-compose') {
        try {
          if (composer.draw()) shown = composed;
        } catch (err) {
          stopComposing(messageOf(err));
          events.changed();
        }
      }
      if (shown === uploaded) {
        var ptr = wasmExports.lf2_frame_rgba_ptr();
        if (!ptr) return;
        uploaded.upload(new Uint8Array(wasmExports.memory.buffer, ptr, FB_BYTES));
      }
      redraw();
    };
    return self;
  }

  function createCanvas2DPresenter(canvas) {
    if (canvas.width !== FB_W || canvas.height !== FB_H) {
      canvas.width = FB_W;
      canvas.height = FB_H;
    }
    var ctx = canvas.getContext('2d', { alpha: false, desynchronized: false }) || canvas.getContext('2d');
    if (!ctx) return null;
    // A GPU reset blanks the canvas; draw the current picture again even if it is not new.
    canvas.addEventListener('contextrestored', function () { presentedSerial = null; }, false);
    var imgData = typeof ctx.createImageData === 'function'
      ? ctx.createImageData(FB_W, FB_H)
      : { width: FB_W, height: FB_H, data: new Uint8ClampedArray(FB_BYTES) };
    return {
      path: 'canvas2d',
      present: function () {
        if (typeof wasmExports.lf2_frame_rgba_ptr !== 'function') return;
        var ptr = wasmExports.lf2_frame_rgba_ptr();
        if (!ptr) return;
        var src = new Uint8ClampedArray(wasmExports.memory.buffer, ptr, FB_BYTES);
        imgData.data.set(src);
        ctx.putImageData(imgData, 0, 0);
      }
    };
  }

  var presenter = null;
  var gpuPresenter = null;
  var canvas2dPresenter = null;
  var contextLosses = 0;
  // Why the GPU is not used any more, until the player asks for it again.
  var gpuFailure = '';
  // The graphics card, once WebGL2 has worked. Stays known after moving away from it.
  var gpuName = '';
  // Why the canvas is drawn without the GPU.
  var fallbackReason = '';
  var renderMode = initialRenderMode();
  // The latest changes of path, oldest first.
  var renderHistory = [];

  function initialRenderMode() {
    var m = /[?&]render=(\w+)/.exec((global.location && global.location.search) || '');
    var mode = m ? m[1] : Module.renderMode;
    return RENDER_MODES.indexOf(mode) >= 0 ? mode : 'auto';
  }

  function announceRenderPath() {
    var status = Module.renderStatus();
    renderHistory.push({
      seconds: Math.round(global.performance.now() / 100) / 10, path: status.path, reason: status.reason
    });
    if (renderHistory.length > 20) renderHistory.shift();
    if (global.console && typeof global.console.info === 'function') {
      global.console.info('[LF2 render] ' + status.path + (status.reason ? ' (' + status.reason + ')' : ''));
    }
    if (typeof Module.onRenderPath === 'function') Module.onRenderPath(status);
  }

  function usePresenter(next, reason) {
    if (gpuPresenter && next !== gpuPresenter) gpuPresenter.hide();
    if (next && next === gpuPresenter) gpuPresenter.show(renderMode !== 'scale');
    presenter = next;
    presentedSerial = null;
    fallbackReason = reason || '';
    announceRenderPath();
  }

  function messageOf(err) {
    return String((err && err.message) || err);
  }

  function useCanvas2D(canvas, reason) {
    if (!canvas2dPresenter) canvas2dPresenter = createCanvas2DPresenter(canvas);
    usePresenter(canvas2dPresenter, reason);
  }

  function choosePresenter(canvas) {
    if (renderMode === 'cpu') {
      useCanvas2D(canvas, 'chosen by the player');
      return;
    }
    if (!gpuPresenter && !gpuFailure) {
      try {
        gpuPresenter = createGpuPresenter(canvas, {
          lost: function () {
            if (++contextLosses >= MAX_CONTEXT_LOSSES) {
              gpuFailure = 'GPU context lost ' + contextLosses + ' times';
            }
            if (presenter !== gpuPresenter) return;
            choosePresenter(canvas);
            presentIfNew();
          },
          changed: function () {
            if (presenter === gpuPresenter) announceRenderPath();
          },
          restored: function (error) {
            if (error) gpuFailure = messageOf(error);
            choosePresenter(canvas);
          }
        });
      } catch (err) {
        gpuFailure = messageOf(err);
      }
    }
    if (gpuFailure) useCanvas2D(canvas, gpuFailure);
    else if (!gpuPresenter.ready()) useCanvas2D(canvas, 'GPU context lost');
    else usePresenter(gpuPresenter, '');
  }

  function ensurePresenter() {
    if (presenter) return presenter;
    var canvas = Module.canvas || (global.document && global.document.getElementById('canvas'));
    if (canvas) choosePresenter(canvas);
    return presenter;
  }

  Module.setRenderMode = function (mode) {
    if (RENDER_MODES.indexOf(mode) < 0 || mode === renderMode) return;
    renderMode = mode;
    contextLosses = 0;
    gpuFailure = '';
    if (!presenter) return;
    presenter = null;
    ensurePresenter();
    presentIfNew();
  };

  // Draws the picture on the screen again with the software rasterizer and counts the pixels that the
  // GPU drew differently. null if the GPU did not draw it. For diagnosis, far too slow for every frame.
  Module.countWrongPixels = function () {
    return presenter && presenter === gpuPresenter ? gpuPresenter.wrongPixels() : null;
  };

  Module.renderStatus = function () {
    var gpu = presenter && presenter === gpuPresenter ? presenter : null;
    var status = {
      mode: renderMode,
      path: presenter ? presenter.path : 'none',
      reason: gpu ? gpu.reason : fallbackReason,
      gpu: gpuName,
      size: gpu ? gpu.size() : [FB_W, FB_H]
    };
    // Atlas usage, and why the last picture was too much for the GPU if it was.
    if (status.path === 'gpu-compose') status.drawing = JSON.parse(utf8ToString(wasmExports.lf2_gpu_status_json()));
    return status;
  };

  // Everything worth knowing when the picture looks wrong. Slow, see `countWrongPixels`.
  Module.renderDiagnostics = function () {
    var report = Module.renderStatus();
    report.wrongPixels = Module.countWrongPixels();
    report.history = renderHistory.slice();
    report.pixelRatio = global.devicePixelRatio || 1;
    report.browser = (global.navigator && global.navigator.userAgent) || '';
    return report;
  };

  // --- Bubble-Phase Keyboard & Canvas Mouse Bridge ---
  var inputInstalled = false;
  var heldVks = new Set();

  function releaseAllKeys() {
    if (!wasmExports || typeof wasmExports.lf2_web_send_vk !== 'function') {
      heldVks.clear();
      return;
    }
    heldVks.forEach(function (vk) {
      wasmExports.lf2_web_send_vk(vk, 0);
    });
    heldVks.clear();
  }

  function installInputListeners() {
    if (inputInstalled || !global.addEventListener) return;
    inputInstalled = true;

    // Registered in bubble phase (capture = false) so index.html's capture gatekeeper runs first.
    global.addEventListener('keydown', function (e) {
      ensureAudioStarted();
      if (!wasmExports || typeof wasmExports.lf2_web_send_vk !== 'function') return;
      var vk = eventToVk(e);
      if (vk > 0) {
        heldVks.add(vk);
        wasmExports.lf2_web_send_vk(vk, 1);
      }
    }, false);

    global.addEventListener('keyup', function (e) {
      if (!wasmExports || typeof wasmExports.lf2_web_send_vk !== 'function') return;
      var vk = eventToVk(e);
      if (vk > 0) {
        heldVks.delete(vk);
        wasmExports.lf2_web_send_vk(vk, 0);
      }
    }, false);

    global.addEventListener('blur', releaseAllKeys, false);
    if (global.document && global.document.addEventListener) {
      global.document.addEventListener('visibilitychange', function () {
        if (global.document.hidden) releaseAllKeys();
        else presentedSerial = null;
      }, false);
    }

    var canvas = Module.canvas || (global.document && global.document.getElementById('canvas'));
    if (canvas && canvas.addEventListener) {
      var sendMouse = function (e) {
        if (!wasmExports || typeof wasmExports.lf2_web_set_mouse !== 'function') return;
        var rect = canvas.getBoundingClientRect ? canvas.getBoundingClientRect() : { left: 0, top: 0, width: FB_W, height: FB_H };
        var rw = rect.width || FB_W;
        var rh = rect.height || FB_H;
        var x = Math.max(0, Math.min(FB_W - 1, Math.floor(((e.clientX - rect.left) * FB_W) / rw)));
        var y = Math.max(0, Math.min(FB_H - 1, Math.floor(((e.clientY - rect.top) * FB_H) / rh)));
        var buttons = typeof e.buttons === 'number' ? (e.buttons >>> 0) : 0;
        wasmExports.lf2_web_set_mouse(x, y, buttons);
      };
      var usePointer = typeof global.PointerEvent !== 'undefined';
      var downEvt = usePointer ? 'pointerdown' : 'mousedown';
      var moveEvt = usePointer ? 'pointermove' : 'mousemove';
      var upEvt = usePointer ? 'pointerup' : 'mouseup';

      canvas.addEventListener(moveEvt, sendMouse, false);
      canvas.addEventListener(downEvt, function (e) {
        ensureAudioStarted();
        if (typeof canvas.focus === 'function') {
          try { canvas.focus({ preventScroll: true }); } catch (_) { canvas.focus(); }
        }
        sendMouse(e);
      }, false);
      canvas.addEventListener(upEvt, sendMouse, false);
      if (usePointer) {
        canvas.addEventListener('pointercancel', sendMouse, false);
      }
    }
  }

  // --- Frame Loop ---
  var rafRunning = false;
  var rafId = 0;
  // Serial of the picture on the canvas. null means unknown, so the next frame is presented.
  var presentedSerial = null;

  function presentIfNew() {
    var p = ensurePresenter();
    if (!p) return;
    // Wasm built before lf2_frame_serial existed redraws every frame: always present.
    var serial = typeof wasmExports.lf2_frame_serial === 'function'
      ? wasmExports.lf2_frame_serial()
      : null;
    if (serial !== null && serial === presentedSerial) return;
    try {
      p.present();
    } catch (err) {
      if (p !== gpuPresenter) throw err;
      gpuFailure = messageOf(err);
      presenter = null;
      presentIfNew();
      return;
    }
    presentedSerial = serial;
  }

  // Stands still while the page brings the files of an edition.
  var framesHeld = false;
  Module.holdFrames = function holdFrames(held) { framesHeld = held; };

  function frameStep(nowMs) {
    if (!rafRunning) return;
    rafId = global.requestAnimationFrame(frameStep);
    if (!wasmExports || framesHeld) return;
    // What the gamepads do now is for the frames that follow.
    if (typeof Module.readDevices === 'function') Module.readDevices();
    // An online room plays the frames whose time has come, so that they are in this picture.
    if (typeof Module.beforeFrame === 'function') Module.beforeFrame(nowMs);
    if (typeof wasmExports.lf2_frame_tick === 'function') {
      wasmExports.lf2_frame_tick(typeof nowMs === 'number' ? nowMs : global.performance.now());
    }
    noteAudioRunning();
    pumpAudioStream();
    flushRollbackOutbound();
    presentIfNew();
  }

  function startFrameLoop() {
    if (rafRunning || typeof global.requestAnimationFrame !== 'function') return;
    rafRunning = true;
    rafId = global.requestAnimationFrame(frameStep);
  }

  Module.callMain = function callMain(_args) {
    if (!wasmExports) throw new Error('LF2 Wasm runtime is not initialized');
    installInputListeners();
    var rc = 0;
    if (typeof wasmExports.main === 'function') {
      rc = wasmExports.main(0, 0);
    } else if (typeof wasmExports.lf2_web_main === 'function') {
      rc = wasmExports.lf2_web_main(0, 0);
    }
    ensurePresenter();
    startFrameLoop();
    return rc;
  };

  // --- Wasm `env` Imports ---
  function readSliceString(ptr, len) {
    if (!wasmExports || !len) return '';
    return dec.decode(memU8().subarray(ptr >>> 0, (ptr >>> 0) + (len >>> 0)));
  }

  function toggleFullscreenHost() {
    var doc = global.document;
    if (!doc) return;
    var frame = doc.getElementById && doc.getElementById('canvasFrame');
    var exitBtn = doc.getElementById && doc.getElementById('exitFull');
    var enterBtn = doc.getElementById && doc.getElementById('fullscreen');
    var isExpanded = !!(frame && (frame.classList.contains('expanded') || doc.fullscreenElement === frame));
    if (isExpanded) {
      if (exitBtn && typeof exitBtn.click === 'function') {
        exitBtn.click();
      } else if (doc.fullscreenElement && typeof doc.exitFullscreen === 'function') {
        doc.exitFullscreen().catch(function () {});
      }
    } else if (enterBtn && typeof enterBtn.click === 'function') {
      enterBtn.click();
    } else if (Module.canvas && typeof Module.canvas.requestFullscreen === 'function') {
      Module.canvas.requestFullscreen().catch(function () {});
    }
  }

  var importObject = {
    env: {
      js_bgm_play: function (ptr, len, vol, loop_) {
        if (typeof global.__lf2BgmPlay === 'function') {
          global.__lf2BgmPlay(readSliceString(ptr, len), vol, Boolean(loop_));
        }
      },
      js_bgm_stop: function () {
        if (typeof global.__lf2BgmStop === 'function') global.__lf2BgmStop();
      },
      js_bgm_pause: function (paused) {
        if (typeof global.__lf2BgmPause === 'function') global.__lf2BgmPause(Boolean(paused));
      },
      js_bgm_volume: function (vol) {
        if (typeof global.__lf2BgmVolume === 'function') global.__lf2BgmVolume(vol);
      },
      js_show_kate_modal: function () {
        if (typeof global.__lf2ShowKateModal === 'function') global.__lf2ShowKateModal();
      },
      js_open_online: function () {
        if (typeof global.__lf2OpenOnline === 'function') global.__lf2OpenOnline();
      },
      js_toggle_fullscreen: function () {
        toggleFullscreenHost();
      },
      js_controls_saved: function (editionIndex, ptr, len) {
        if (typeof global.__lf2ControlsSaved !== 'function') return 0;
        return global.__lf2ControlsSaved(editionIndex, readSliceString(ptr, len)) ? 1 : 0;
      },
      js_now_ms: function () {
        return (global.performance && typeof global.performance.now === 'function')
          ? global.performance.now()
          : Date.now();
      },
      js_log: function (level, ptr, len) {
        var msg = readSliceString(ptr, len);
        if (level >= 2 && typeof Module.printErr === 'function') Module.printErr(msg);
        else if (typeof Module.print === 'function') Module.print(msg);
      }
    }
  };

  // Exports that can start or stop sounds outside the frame loop (e.g. online steps in a hidden tab).
  var AUDIO_EMITTERS = [
    'lf2_web_reload_edition', 'lf2_web_set_master_volume', 'lf2_web_quick_vs', 'lf2_web_quick_stage',
    'lf2_web_online_step', 'lf2_web_online_play', 'lf2_web_online_catchup', 'lf2_web_online_end'
  ];

  function thenPumpAudio(fn) {
    return function () {
      var ret = fn.apply(null, arguments);
      pumpAudioStream();
      return ret;
    };
  }

  function bindExports(exports) {
    wasmExports = exports;
    Module.asm = exports;
    Module.memory = exports.memory;

    // Bind explicit contract functions
    for (var i = 0; i < WEB_EXPORTS.length; i++) {
      var name = WEB_EXPORTS[i];
      if (typeof exports[name] === 'function') {
        if (name === 'lf2_web_test_sound') {
          Module._lf2_web_test_sound = (function (fn) {
            return function () {
              ensureAudioStarted();
              var ret = fn();
              pumpAudioStream();
              return ret;
            };
          })(exports[name]);
        } else if (name === 'lf2_web_online_begin') {
          Module._lf2_web_online_begin = (function (fn) {
            return function (mode, map, diff, seed, local, s0, s1, s2, s3, s4, s5, s6, s7) {
              return fn(
                mode | 0, map | 0, diff | 0, seed >>> 0, local | 0,
                s0 >>> 0, s1 >>> 0, s2 >>> 0, s3 >>> 0,
                s4 >>> 0, s5 >>> 0, s6 >>> 0, s7 >>> 0
              );
            };
          })(exports[name]);
        } else if (AUDIO_EMITTERS.indexOf(name) >= 0) {
          Module['_' + name] = thenPumpAudio(exports[name]);
        } else {
          Module['_' + name] = exports[name];
        }
      }
    }

    if (typeof exports.main === 'function') {
      Module._main = exports.main;
    } else if (typeof exports.lf2_web_main === 'function') {
      Module._main = exports.lf2_web_main;
    }

    // Bind any additional exported functions (e.g. qa_* or future lf2_web_* exports)
    var keys = Object.keys(exports);
    for (var k = 0; k < keys.length; k++) {
      var ek = keys[k];
      if (typeof exports[ek] === 'function' && !Object.prototype.hasOwnProperty.call(Module, '_' + ek)) {
        Module['_' + ek] = exports[ek];
      }
    }

    wasmReady = true;
    flushStagedVfs();
  }

  var wasmUrl = '';

  function keepModule(res) {
    wasmModule = res.module || null;
    return res.instance;
  }

  function fetchWasmBytes() {
    if (!wasmUrl) return Promise.resolve(new Uint8Array(Module.wasmBinary).slice().buffer);
    return global.fetch(wasmUrl).then(function (resp) {
      if (!resp.ok) throw new Error('HTTP ' + resp.status + ' loading ' + wasmUrl);
      return resp.arrayBuffer();
    });
  }

  function instantiateWasm() {
    if (Module.wasmBinary) {
      return WebAssembly.instantiate(Module.wasmBinary, importObject).then(function (res) {
        return res.instance ? keepModule(res) : res;
      });
    }
    var prefix = getScriptPrefix();
    wasmUrl = typeof Module.locateFile === 'function'
      ? Module.locateFile('lf2_kate.wasm', prefix)
      : (prefix + 'lf2_kate.wasm');
    var fetchPromise = global.fetch(wasmUrl).then(function (resp) {
      if (!resp.ok) throw new Error('HTTP ' + resp.status + ' loading ' + wasmUrl);
      return resp;
    });
    if (typeof WebAssembly.instantiateStreaming === 'function') {
      return WebAssembly.instantiateStreaming(fetchPromise, importObject).then(keepModule).catch(function () {
        return global.fetch(wasmUrl)
          .then(function (r) {
            if (!r.ok) throw new Error('HTTP ' + r.status + ' loading ' + wasmUrl);
            return r.arrayBuffer();
          })
          .then(function (buf) { return WebAssembly.instantiate(buf, importObject); })
          .then(keepModule);
      });
    }
    return fetchPromise
      .then(function (r) { return r.arrayBuffer(); })
      .then(function (buf) { return WebAssembly.instantiate(buf, importObject); })
      .then(keepModule);
  }

  Module.ready = instantiateWasm().then(function (instance) {
    bindExports(instance.exports);
    if (typeof Module.onRuntimeInitialized === 'function') {
      Module.onRuntimeInitialized();
    }
    if (!Module.noInitialRun) {
      Module.callMain([]);
    }
    return Module;
  }).catch(function (err) {
    if (typeof Module.printErr === 'function') Module.printErr(String(err));
    else if (global.console && global.console.error) global.console.error('[LF2 loader]', err);
    if (typeof Module.onAbort === 'function') Module.onAbort(err);
    throw err;
  });
})(typeof globalThis !== 'undefined' ? globalThis : window);

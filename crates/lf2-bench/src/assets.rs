//! Asset preparation cases: everything that runs between a downloaded pack and the first frame.

use crate::{raster, Case};
use flate2::{write::ZlibEncoder, Compression};
use lf2_audio::{build_pcm_wav, decode_and_resample_44k};
use lf2_data::{decompress_zlib, decompress_zstd};
use lf2_render::{
    decode_bmp, encode_bmp_24bpp_dims, encode_bmp_8bpp, smooth_sprite_edges, unpack_rgba,
    RowSpanSprite,
};
use lf2_stream::security::{compress_zstd_pure, sha256_hex};
use std::hint::black_box;
use std::io::Write;

pub fn cases() -> Vec<Case> {
    let sheet = raster::sprite_sheet();
    let (w, h) = (sheet.width, sheet.height);
    let bmp24 = encode_bmp_24bpp_dims(w, h, &sheet.to_rgba_bytes()).expect("encode 24bpp sheet");
    let bmp8 = {
        let palette: Vec<(u8, u8, u8)> = (0..=255).map(|i| (i, 255 - i, i / 2)).collect();
        let indices: Vec<u8> = sheet.pixels.iter().map(|&px| unpack_rgba(px).0).collect();
        encode_bmp_8bpp(w, h, &palette, &indices).expect("encode 8bpp sheet")
    };
    let zstd = compress_zstd_pure(&bmp24);
    let zlib = {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&bmp24).expect("deflate into memory");
        encoder.finish().expect("deflate into memory")
    };
    let wav = {
        let pcm: Vec<u8> = (0..22_050i32)
            .flat_map(|i| ((i * 37 % 20_000 - 10_000) as i16).to_le_bytes())
            .collect();
        build_pcm_wav(1, 22_050, 16, 16, &pcm, &[])
    };

    let keyed = decode_bmp(&bmp24, true).expect("decode 24bpp sheet");
    let mut smoothed = keyed.clone();
    let mut scratch = keyed.clone();
    smooth_sprite_edges(&mut smoothed, 79, 79);
    let hashed = bmp24.clone();

    vec![
        Case::new("assets/decode-8bpp-sheet", move || {
            black_box(decode_bmp(black_box(&bmp8), true).expect("decode"));
        }),
        Case::new("assets/decode-24bpp-sheet", move || {
            black_box(decode_bmp(black_box(&bmp24), true).expect("decode"));
        }),
        Case::new("assets/smooth-edges", move || {
            scratch.pixels.copy_from_slice(&keyed.pixels);
            smooth_sprite_edges(black_box(&mut scratch), 79, 79);
        }),
        Case::new("assets/compile-row-spans", move || {
            black_box(RowSpanSprite::from_image(black_box(&smoothed)));
        }),
        Case::new("assets/unpack-zstd", move || {
            black_box(decompress_zstd(black_box(&zstd)).expect("zstd"));
        }),
        Case::new("assets/unpack-zlib", move || {
            black_box(decompress_zlib(black_box(&zlib)).expect("zlib"));
        }),
        Case::new("assets/sha256", move || {
            black_box(sha256_hex(black_box(&hashed)));
        }),
        Case::new("assets/decode-wav", move || {
            black_box(decode_and_resample_44k(black_box(&wav)).expect("wav"));
        }),
    ]
}

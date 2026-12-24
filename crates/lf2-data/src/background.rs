//! `bg.dat` multi-layer parallax parser (`0x0040c160`) and layer X projection (`0x0041a250`).

use lf2_core::{accumulate_token_crc, WINDOW_WIDTH};

/// Single parallax layer descriptor within a background (`bg_layer_t`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BgLayer {
    pub path: String,
    pub transparency: i32,
    pub width: i32,
    pub height: i32,
    pub x: i32,
    pub y: i32,
    pub loop_x: i32,
    pub rect_x: i32,
    pub rect_y: i32,
    pub rect_w: i32,
    pub rect_h: i32,
    pub rect_color: i32,
    pub rect_rgb: u32,
    /// Raw RGB565 value of a 16-bit `rect:` fill (`None` for `rect32:` and bitmap layers).
    pub rect_rgb565: Option<u16>,
    pub has_rgb24: bool,
    pub has_rect: bool,
    pub is_rect: bool,
    pub cc: i32,
    pub c1: i32,
    pub c2: i32,
}

/// Stage background definition loaded from `bg.dat` (`0x0040c160`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BackgroundDef {
    pub id: i32,
    pub name: String,
    pub width: i32,
    pub zboundary_min: i32,
    pub zboundary_max: i32,
    pub perspective: [i32; 2],
    pub shadow_path: String,
    pub shadow_w: i32,
    pub shadow_h: i32,
    pub layers: Vec<BgLayer>,
}

impl Default for BackgroundDef {
    fn default() -> Self {
        Self {
            id: -1,
            name: String::new(),
            width: WINDOW_WIDTH,
            zboundary_min: 370,
            zboundary_max: 510,
            perspective: [0, 0],
            shadow_path: r"bg\sys\hkc\s.bmp".into(),
            shadow_w: 37,
            shadow_h: 9,
            layers: Vec::new(),
        }
    }
}

/// 1:1 16-bit RGB565 -> 24-bit RGB888 conversion from `0x0040C710`.
#[inline]
pub const fn convert_rect16_to_rgb24(u: u32) -> u32 {
    let r5 = ((u as i32) >> 11) as u32 & 0x1F;
    let g6 = ((u as i32) >> 5) as u32 & 0x3F;
    let b5 = u & 0x1F;
    (((r5.wrapping_mul(0x200).wrapping_add(g6))
        .wrapping_mul(0x80)
        .wrapping_add(b5))
    .wrapping_mul(8))
    .wrapping_add(0x0007_0707)
}

/// Builds the built-in Default Arena 99 ("Lee On Road") background definition.
pub fn default_arena_99() -> BackgroundDef {
    BackgroundDef {
        id: 99,
        name: "Lee On Road".into(),
        width: 2400,
        zboundary_min: 350,
        zboundary_max: 470,
        perspective: [0, 0],
        shadow_path: "shadow1".into(),
        shadow_w: 37,
        shadow_h: 9,
        layers: vec![
            BgLayer {
                path: "back99_1".into(),
                width: 2400,
                ..Default::default()
            },
            BgLayer {
                path: "back99_2".into(),
                width: 2400,
                ..Default::default()
            },
            BgLayer {
                path: "back99_3".into(),
                width: 2400,
                ..Default::default()
            },
        ],
    }
}

impl BackgroundDef {
    /// Parses decrypted `bg.dat` plaintext with 1:1 parity to `0x0040c160`.
    pub fn parse_content(content: &str, mut inout_crc: Option<&mut i32>) -> Self {
        let mut bg = Self::default();
        let mut stream = BgStream::new(content);

        while let Some(token) = stream.next_token() {
            if token.starts_with('#') {
                stream.skip_line();
                continue;
            }
            if let Some(crc) = inout_crc.as_deref_mut() {
                accumulate_token_crc(token.as_bytes(), crc);
            }

            match token {
                "name:" => {
                    if let Some(raw_name) = stream.next_token() {
                        let truncated = if raw_name.len() > 29 {
                            &raw_name[..29]
                        } else {
                            raw_name
                        };
                        bg.name = truncated.replace('_', " ");
                    }
                }
                "width:" => {
                    if let Some(v) = stream.read_i32() {
                        bg.width = v;
                    }
                }
                "zboundary:" => {
                    if let Some(v1) = stream.read_i32() {
                        bg.zboundary_min = v1;
                    }
                    if let Some(v2) = stream.read_i32() {
                        bg.zboundary_max = v2;
                    }
                }
                "perspective:" => {
                    if let Some(v1) = stream.read_i32() {
                        bg.perspective[0] = v1;
                    }
                    if let Some(v2) = stream.read_i32() {
                        bg.perspective[1] = v2;
                    }
                }
                "shadow:" => {
                    if let Some(path) = stream.next_token() {
                        bg.shadow_path = path.to_string();
                        let saved = stream.pos;
                        if stream.next_token().is_some() {
                            if let (Some(w), Some(h)) = (stream.read_i32(), stream.read_i32()) {
                                bg.shadow_w = w;
                                bg.shadow_h = h;
                            } else {
                                stream.pos = saved;
                            }
                        }
                    }
                }
                "shadowsize:" => {
                    if let Some(w) = stream.read_i32() {
                        bg.shadow_w = w;
                    }
                    if let Some(h) = stream.read_i32() {
                        bg.shadow_h = h;
                    }
                }
                "layer:" => {
                    if let Some(path) = stream.next_token() {
                        let mut layer = BgLayer {
                            path: path.to_string(),
                            ..Default::default()
                        };
                        if path == "rect:" {
                            let raw16 = stream.read_u32_or_zero();
                            layer.rect_rgb = convert_rect16_to_rgb24(raw16);
                            layer.rect_rgb565 = Some(raw16 as u16);
                            layer.rect_color = layer.rect_rgb as i32;
                            layer.has_rgb24 = true;
                            layer.is_rect = true;
                            layer.has_rect = true;
                        } else if path == "rect32:" {
                            let raw32 = stream.read_u32_or_zero();
                            layer.rect_rgb = raw32;
                            layer.rect_rgb565 = None;
                            layer.rect_color = raw32 as i32;
                            layer.has_rgb24 = true;
                            layer.is_rect = true;
                            layer.has_rect = true;
                        }

                        while let Some(ltok) = stream.next_token() {
                            if ltok == "layer_end" {
                                break;
                            }
                            if ltok.starts_with('#') {
                                stream.skip_line();
                                continue;
                            }
                            match ltok {
                                "transparency:" => {
                                    if let Some(v) = stream.read_i32() {
                                        layer.transparency = v;
                                    }
                                }
                                "width:" => {
                                    if let Some(v) = stream.read_i32() {
                                        layer.width = v;
                                    }
                                }
                                "height:" => {
                                    if let Some(v) = stream.read_i32() {
                                        layer.height = v;
                                    }
                                }
                                "x:" => {
                                    if let Some(v) = stream.read_i32() {
                                        layer.x = v;
                                    }
                                }
                                "y:" => {
                                    if let Some(v) = stream.read_i32() {
                                        layer.y = v;
                                    }
                                }
                                "loop:" => {
                                    if let Some(v) = stream.read_i32() {
                                        layer.loop_x = v;
                                    }
                                }
                                "cc:" => {
                                    if let Some(v) = stream.read_i32() {
                                        layer.cc = v;
                                    }
                                }
                                "c1:" => {
                                    if let Some(v) = stream.read_i32() {
                                        layer.c1 = v;
                                    }
                                }
                                "c2:" => {
                                    if let Some(v) = stream.read_i32() {
                                        layer.c2 = v;
                                    }
                                }
                                "rect:" => {
                                    let raw16 = stream.read_u32_or_zero();
                                    layer.rect_rgb = convert_rect16_to_rgb24(raw16);
                                    layer.rect_rgb565 = Some(raw16 as u16);
                                    layer.rect_color = layer.rect_rgb as i32;
                                    layer.has_rgb24 = true;
                                    layer.is_rect = true;
                                    layer.has_rect = true;
                                }
                                "rect32:" => {
                                    let raw32 = stream.read_u32_or_zero();
                                    layer.rect_rgb = raw32;
                                    layer.rect_rgb565 = None;
                                    layer.rect_color = raw32 as i32;
                                    layer.has_rgb24 = true;
                                    layer.is_rect = true;
                                    layer.has_rect = true;
                                }
                                _ => {}
                            }
                        }
                        bg.layers.push(layer);
                    }
                }
                _ => {}
            }
        }

        bg
    }

    /// Calculates authentic parallax horizontal screen position for a layer (`0x0041a250`).
    pub fn calculate_layer_x(&self, layer_idx: usize, camera_x: i32) -> i32 {
        let Some(layer) = self.layers.get(layer_idx) else {
            return 0;
        };
        if self.width <= WINDOW_WIDTH {
            return layer.x;
        }
        let layer_w_diff = layer.width - WINDOW_WIDTH;
        let total_w_diff = self.width - WINDOW_WIDTH;
        if total_w_diff == 0 {
            return layer.x;
        }
        let numerator = i64::from(layer_w_diff) * i64::from(camera_x);
        let offset = -((numerator / i64::from(total_w_diff)) as i32);
        layer.x + offset
    }
}

struct BgStream<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> BgStream<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(
                self.bytes[self.pos],
                b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C
            )
        {
            self.pos += 1;
        }
    }

    fn next_token(&mut self) -> Option<&'a str> {
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            return None;
        }
        let start = self.pos;
        while self.pos < self.bytes.len()
            && !matches!(
                self.bytes[self.pos],
                b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C
            )
        {
            self.pos += 1;
        }
        std::str::from_utf8(&self.bytes[start..self.pos]).ok()
    }

    fn read_i32(&mut self) -> Option<i32> {
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            return None;
        }
        let save = self.pos;
        let neg = if self.bytes[self.pos] == b'-' {
            self.pos += 1;
            true
        } else if self.bytes[self.pos] == b'+' {
            self.pos += 1;
            false
        } else {
            false
        };
        let dstart = self.pos;
        let mut acc = 0u32;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            acc = acc
                .wrapping_mul(10)
                .wrapping_add(u32::from(self.bytes[self.pos] - b'0'));
            self.pos += 1;
        }
        if self.pos == dstart {
            self.pos = save;
            return None;
        }
        Some(if neg {
            0u32.wrapping_sub(acc) as i32
        } else {
            acc as i32
        })
    }

    fn read_u32_or_zero(&mut self) -> u32 {
        self.read_i32().map(|v| v as u32).unwrap_or(0)
    }

    fn skip_line(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
            self.pos += 1;
        }
        if self.pos < self.bytes.len() {
            self.pos += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_layers_parallax_and_rect16_color() {
        let src = r#"
name: HK_Coliseum
width: 2400
zboundary: 355 540
perspective: 250 150
shadow: bg\sys\hkc\s.bmp shadowsize: 37 9
layer:
  bg\sys\hkc\sky.bmp
  transparency: 0 width: 1200 x: 0 y: 0
layer_end
layer:
  rect: 63488
  width: 2400 height: 100 x: 0 y: 0
layer_end
"#;
        let mut crc = 0i32;
        let bg = BackgroundDef::parse_content(src, Some(&mut crc));
        assert_eq!(bg.name, "HK Coliseum");
        assert_eq!(bg.width, 2400);
        assert_eq!(bg.zboundary_min, 355);
        assert_eq!(bg.zboundary_max, 540);
        assert_eq!(bg.perspective, [250, 150]);
        assert_eq!(bg.shadow_w, 37);
        assert_eq!(bg.shadow_h, 9);
        assert_eq!(bg.layers.len(), 2);
        assert!(bg.layers[1].is_rect);
        // 63488 = 0xF800 (pure red in RGB565) -> 0xFF0707
        assert_eq!(bg.layers[1].rect_rgb, 0x00FF_0707);
        // Parallax check: (1200 - 794) * 803 / (2400 - 794) = 406 * 803 / 1606 = 203 -> -203
        assert_eq!(bg.calculate_layer_x(0, 803), -203);
        assert_ne!(crc, 0);
    }
}

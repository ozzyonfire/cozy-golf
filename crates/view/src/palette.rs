//! The palette: late-summer afternoon. Every colour on screen comes from here,
//! either directly or via a ramp (dark → light) that shading dithers along.

use crate::Rgba;

pub const fn hex(v: u32) -> Rgba {
    Rgba((v >> 16) as u8, (v >> 8) as u8, v as u8, 255)
}

pub const INK: Rgba = hex(0x2a2836);
/// Shadows tint toward this (warm plum) instead of black.
pub const SHADOW: Rgba = hex(0x3a2f52);
pub const CREAM: Rgba = hex(0xf6efdc);
pub const CREAM_DARK: Rgba = hex(0xd9ccb0);
pub const RED: Rgba = hex(0xd9574f);
pub const YELLOW: Rgba = hex(0xf4d06f);
pub const PINK: Rgba = hex(0xe88a9a);
pub const LAVENDER: Rgba = hex(0x9d86c8);
pub const WHITE: Rgba = hex(0xfbf8ef);

pub const GRASS: [Rgba; 6] = [hex(0x24473a), hex(0x2f5a3c), hex(0x3f7a44), hex(0x5c9b4c), hex(0x86bc5a), hex(0xb5d873)];
pub const PUTTING: [Rgba; 5] = [hex(0x4f8f4a), hex(0x6fae55), hex(0x8fca68), hex(0xadd97c), hex(0xcbe99a)];
pub const SAND: [Rgba; 5] = [hex(0xa07c4c), hex(0xc9a66b), hex(0xe0c48a), hex(0xf1dcaa), hex(0xfbeecb)];
pub const DIRT: [Rgba; 5] = [hex(0x3d2a2e), hex(0x5a3b33), hex(0x7a5038), hex(0x9b6a46), hex(0xb8875a)];
pub const WATER: [Rgba; 6] = [hex(0x223f5e), hex(0x2b5373), hex(0x356d8c), hex(0x4c8fae), hex(0x73b5cc), hex(0xc4ecec)];
pub const FOREST: [Rgba; 4] = [hex(0x1d3a30), hex(0x24473a), hex(0x2f5a3c), hex(0x3f7a44)];
pub const BLOSSOM: [Rgba; 6] = [hex(0x6e3a55), hex(0x8f4f6e), hex(0xb8607a), hex(0xe88a9a), hex(0xf4b6c0), hex(0xfbe0e4)];
pub const ROCK: [Rgba; 4] = [hex(0x4a4556), hex(0x6a6478), hex(0x8d879b), hex(0xb3aec0)];
pub const BARK: [Rgba; 3] = [hex(0x4a3226), hex(0x6e4a32), hex(0x8f6a48)];
pub const SKY: [Rgba; 3] = [hex(0x9fcfc9), hex(0xc4e0cf), hex(0xeee3c4)];

/// Colours available to text-defined sprites (content/art/sprites.txt).
pub fn sprite_color(c: char) -> Option<Option<Rgba>> {
    Some(Some(match c {
        '.' => return Some(None),
        'k' => INK,
        'K' => hex(0x4a4260),
        '0'..='5' => GRASS[c as usize - '0' as usize],
        'g' => PUTTING[2],
        't' => BARK[0],
        'T' => BARK[1],
        'b' => BARK[2],
        'm' => DIRT[1],
        'r' => RED,
        'R' => hex(0xa33d3f),
        'w' => WHITE,
        'W' => hex(0xd8cfc0),
        'y' => YELLOW,
        'Y' => hex(0xd0a04a),
        'p' => PINK,
        'P' => hex(0xb8607a),
        'v' => LAVENDER,
        's' => hex(0xf2c9a0),
        'S' => hex(0xc98f6e),
        'o' => hex(0xe9c77b),
        'O' => hex(0xb8904e),
        'c' => hex(0x73b5cc),
        'C' => hex(0x3f7ea0),
        'n' => ROCK[2],
        'N' => ROCK[3],
        _ => return None,
    }))
}

/// 4×4 ordered-dither threshold in [0, 1).
pub fn bayer(x: i32, y: i32) -> f32 {
    const M: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    M[((y & 3) * 4 + (x & 3)) as usize] as f32 / 16.0
}

/// Pick a ramp colour for a fractional index, dithering between neighbours.
pub fn ramp(r: &[Rgba], idx: f32, x: i32, y: i32) -> Rgba {
    // At palette index magnitudes, rounding after subtracting half a step
    // is equivalent to rounding down. The unsigned cast also clamps below zero.
    let i = (idx + bayer(x, y)) as usize;
    r[i.min(r.len() - 1)]
}

pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Rgba(l(a.0, b.0), l(a.1, b.1), l(a.2, b.2), 255)
}

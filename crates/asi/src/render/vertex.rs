//! The vertex the engine hands the renderer, and the mapping to clip space.
//!
//! The engine does its own transform, lighting, fog and clipping, then submits
//! pre-transformed, screen-space vertices: 40 bytes when two texture-coordinate
//! sets are active (state `0x2A`), 32 bytes with one. The field order below is
//! the plug-in's own `TlVertex` declaration, not an inference: position
//! `x, y, z, rhw`, then `diffuse`, `specular`, then `u0, v0` and `u1, v1`. The
//! declarations pin `sizeof(TlVertex) == 40` and `offsetof(m_U1) == 32`, and the
//! engine's staging loop copies ten dwords per vertex.
//!
//! The reciprocal homogeneous weight leaves screen position unchanged, but
//! controls perspective-correct interpolation of texture coordinates, colour
//! and fog. The original renderer falls back to unit weight for invalid values.
//!
//! The screen mapping mirrors the plug-in's scene shader exactly, including the
//! half-pixel offset that moves D3D7's integer pixel centres to D3D11's
//! half-integer ones:
//!
//! ```text
//! ndc.x = (x + 0.5) * 2 / target.width  - 1
//! ndc.y = 1 - (y + 0.5) * 2 / target.height
//! ```
//!
//! `target` is the *logical* frame the engine draws, which is what the plug-in
//! divides by; the render target is often larger and the viewport stretches the
//! same picture over it.
// The decoded vertex view and the full field list are the contract this module
// documents: the loader itself only needs the offsets its input layout binds and
// the target mapping, while the headless comparison decodes vertices.
#![cfg_attr(not(test), allow(dead_code))]

/// Vertex stride with one texture-coordinate set.
pub const STRIDE_ONE_UV: u32 = 32;
/// Vertex stride with two texture-coordinate sets.
pub const STRIDE_TWO_UV: u32 = 40;

/// Byte offsets of the vertex fields.
pub const OFFSET_X: u32 = 0;
pub const OFFSET_Y: u32 = 4;
pub const OFFSET_Z: u32 = 8;
pub const OFFSET_RHW: u32 = 12;
pub const OFFSET_DIFFUSE: u32 = 16;
pub const OFFSET_SPECULAR: u32 = 20;
pub const OFFSET_U0: u32 = 24;
pub const OFFSET_V0: u32 = 28;
pub const OFFSET_U1: u32 = 32;
pub const OFFSET_V1: u32 = 36;

/// State id that selects the second texture-coordinate set, which is what makes a
/// vertex 40 bytes instead of 32.
///
/// The trace has not yet settled whether all four submission functions drive this
/// id, or `0x29` as well, so the read stays behind one function per draw.
pub const STATE_SECOND_UV: u32 = 0x2A;

/// `true` when `stride` is one of the two the engine uses.
#[must_use]
pub fn is_known_stride(stride: u32) -> bool {
    stride == STRIDE_ONE_UV || stride == STRIDE_TWO_UV
}

/// One decoded vertex.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub rhw: f32,
    pub diffuse: u32,
    /// Carries the fog factor in its high byte when the fog table is active.
    pub specular: u32,
    pub uv0: [f32; 2],
    pub uv1: [f32; 2],
}

impl Vertex {
    /// Decodes the vertex at the start of `bytes`.
    ///
    /// The second texture-coordinate pair is reported as zero for a 32-byte
    /// vertex, which is the single-UV form.
    #[must_use]
    pub fn decode(bytes: &[u8], stride: u32) -> Option<Self> {
        let field = |offset: u32| -> Option<u32> {
            let at = offset as usize;
            bytes
                .get(at..at + 4)
                .map(|value| u32::from_le_bytes([value[0], value[1], value[2], value[3]]))
        };
        let float = |offset: u32| field(offset).map(f32::from_bits);

        Some(Self {
            x: float(OFFSET_X)?,
            y: float(OFFSET_Y)?,
            z: float(OFFSET_Z)?,
            rhw: float(OFFSET_RHW)?,
            diffuse: field(OFFSET_DIFFUSE)?,
            specular: field(OFFSET_SPECULAR)?,
            uv0: [float(OFFSET_U0)?, float(OFFSET_V0)?],
            uv1: if stride == STRIDE_TWO_UV {
                [float(OFFSET_U1)?, float(OFFSET_V1)?]
            } else {
                [0.0, 0.0]
            },
        })
    }

    /// Fog factor the plug-in derives from `specular.a`.
    #[must_use]
    pub fn fog(&self) -> f32 {
        ((self.specular >> 24) & 0xFF) as f32 / 255.0
    }

    /// Diffuse colour as `[r, g, b, a]` in `0..=1`.
    ///
    /// The engine stores `0xAARRGGBB`, so the low byte is blue.
    #[must_use]
    pub fn diffuse_rgba(&self) -> [f32; 4] {
        [
            ((self.diffuse >> 16) & 0xFF) as f32 / 255.0,
            ((self.diffuse >> 8) & 0xFF) as f32 / 255.0,
            (self.diffuse & 0xFF) as f32 / 255.0,
            ((self.diffuse >> 24) & 0xFF) as f32 / 255.0,
        ]
    }
}

/// The logical frame the engine draws into.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub width: f32,
    pub height: f32,
}

impl Target {
    /// A target of the given size, refusing degenerate sizes rather than
    /// dividing by zero.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        Some(Self {
            width: width as f32,
            height: height as f32,
        })
    }

    /// Clip-space position of a screen-space vertex.
    #[must_use]
    pub fn clip(&self, x: f32, y: f32, z: f32) -> [f32; 4] {
        [
            (x + 0.5) * 2.0 / self.width - 1.0,
            1.0 - (y + 0.5) * 2.0 / self.height,
            z.clamp(0.0, 1.0),
            1.0,
        ]
    }
}

/// What one accelerated draw needs beyond the vertex stream itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// The logical frame the engine draws, which the mapping divides by.
    pub target: Target,
    /// Fog colour, or `None` when the engine has fog off.
    pub fog: Option<[f32; 3]>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes one little-endian `f32` into a vertex image.
    fn put(bytes: &mut [u8], offset: u32, value: f32) {
        bytes[offset as usize..offset as usize + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn vertex_bytes(stride: u32, x: f32, y: f32, z: f32, uv: [f32; 4]) -> Vec<u8> {
        let mut bytes = vec![0_u8; stride as usize];
        put(&mut bytes, OFFSET_X, x);
        put(&mut bytes, OFFSET_Y, y);
        put(&mut bytes, OFFSET_Z, z);
        put(&mut bytes, OFFSET_RHW, 1.0);
        // 0xAARRGGBB: opaque orange.
        bytes[OFFSET_DIFFUSE as usize..OFFSET_DIFFUSE as usize + 4]
            .copy_from_slice(&0xFF80_4010_u32.to_le_bytes());
        // Fog factor 0x80 in the specular high byte.
        bytes[OFFSET_SPECULAR as usize..OFFSET_SPECULAR as usize + 4]
            .copy_from_slice(&0x8080_8080_u32.to_le_bytes());
        put(&mut bytes, OFFSET_U0, uv[0]);
        put(&mut bytes, OFFSET_V0, uv[1]);
        if stride == STRIDE_TWO_UV {
            put(&mut bytes, OFFSET_U1, uv[2]);
            put(&mut bytes, OFFSET_V1, uv[3]);
        }
        bytes
    }
    #[test]
    fn the_layout_is_the_plugins_declaration() {
        assert_eq!(STRIDE_TWO_UV, 40);
        assert_eq!(STRIDE_ONE_UV, 32);
        // `offsetof(TlVertex, m_U1) == 32` is the value the plug-in asserts.
        assert_eq!(OFFSET_U1, 32);
        assert_eq!(OFFSET_RHW, 12);
        assert_eq!(OFFSET_DIFFUSE, 16);
        assert_eq!(OFFSET_SPECULAR, 20);
        assert!(is_known_stride(40) && is_known_stride(32));
        assert!(!is_known_stride(36));
    }

    #[test]
    fn a_two_uv_vertex_decodes_every_field_in_place() {
        let bytes = vertex_bytes(40, 12.5, 30.25, 0.5, [0.0, 0.25, 0.75, 1.0]);
        let vertex = Vertex::decode(&bytes, 40).expect("decodes");
        assert_eq!(vertex.x, 12.5);
        assert_eq!(vertex.y, 30.25);
        assert_eq!(vertex.z, 0.5);
        assert_eq!(vertex.uv0, [0.0, 0.25]);
        assert_eq!(vertex.uv1, [0.75, 1.0]);
        assert_eq!(vertex.diffuse, 0xFF80_4010);
        assert!((vertex.fog() - 128.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn a_one_uv_vertex_stops_after_the_first_pair() {
        let bytes = vertex_bytes(32, 1.0, 2.0, 3.0, [0.5, 0.5, 0.0, 0.0]);
        let vertex = Vertex::decode(&bytes, 32).expect("decodes");
        assert_eq!(vertex.uv0, [0.5, 0.5]);
        assert_eq!(vertex.uv1, [0.0, 0.0]);
    }

    #[test]
    fn a_truncated_vertex_is_reported_rather_than_read() {
        assert!(Vertex::decode(&[], 40).is_none());
        assert!(Vertex::decode(&[0_u8; 39], 40).is_none());
        assert!(Vertex::decode(&[0_u8; 32], 32).is_some());
    }

    #[test]
    fn the_diffuse_byte_order_is_argb() {
        let vertex = Vertex::decode(&vertex_bytes(32, 0.0, 0.0, 0.0, [0.0; 4]), 32).unwrap();
        let rgba = vertex.diffuse_rgba();
        assert!((rgba[0] - 0x80 as f32 / 255.0).abs() < 1e-6, "red");
        assert!((rgba[1] - 0x40 as f32 / 255.0).abs() < 1e-6, "green");
        assert!((rgba[2] - 0x10 as f32 / 255.0).abs() < 1e-6, "blue");
        assert_eq!(rgba[3], 1.0, "alpha");
    }

    #[test]
    fn the_screen_mapping_carries_the_half_pixel_offset() {
        let target = Target::new(640, 480).expect("target");
        // The first pixel's centre maps just inside clip space:
        // (0 + 0.5) * 2 / 640 - 1.
        let left = target.clip(0.0, 0.0, 0.0);
        assert!((left[0] - (-0.998_437_5)).abs() < 1e-6, "{left:?}");
        // `y` runs the other way: 1 - (0 + 0.5) * 2 / 480.
        assert!((left[1] - 0.997_916_7).abs() < 1e-6, "{left:?}");
        assert_eq!(left[2], 0.0);
        assert_eq!(left[3], 1.0);

        let right = target.clip(639.0, 479.0, 1.0);
        assert!((right[0] - 0.998_437_5).abs() < 1e-6, "{right:?}");
        assert!((right[1] - (-0.997_916_7)).abs() < 1e-6, "{right:?}");
        assert_eq!(right[2], 1.0);
    }

    #[test]
    fn the_centre_of_the_frame_maps_to_the_centre_of_clip_space() {
        let target = Target::new(640, 480).expect("target");
        let centre = target.clip(319.5, 239.5, 0.5);
        assert!(centre[0].abs() < 1e-6, "{centre:?}");
        assert!(centre[1].abs() < 1e-6, "{centre:?}");
    }

    #[test]
    fn depth_is_clamped_to_the_clip_range() {
        let target = Target::new(640, 480).expect("target");
        assert_eq!(target.clip(0.0, 0.0, -1.0)[2], 0.0);
        assert_eq!(target.clip(0.0, 0.0, 2.0)[2], 1.0);
    }

    #[test]
    fn a_degenerate_target_is_refused() {
        assert!(Target::new(0, 480).is_none());
        assert!(Target::new(640, 0).is_none());
    }

    #[test]
    fn the_mapping_stretches_with_the_target() {
        // The same pixel coordinate occupies a smaller share of a larger frame,
        // which is how the plug-in stretches one picture over the render target.
        let small = Target::new(640, 480)
            .expect("target")
            .clip(320.0, 240.0, 0.0);
        let large = Target::new(1920, 1440)
            .expect("target")
            .clip(320.0, 240.0, 0.0);
        assert!(small[0] > large[0]);
    }
}

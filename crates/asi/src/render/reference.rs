//! A CPU rasteriser, written to judge the accelerated pipeline's output.
//!
//! This is not a renderer and not a copy of anything: it reproduces exactly the
//! arithmetic the two shaders and the fixed-function state around them perform,
//! for the headless test only. Every step is deliberately literal so a mistake in
//! the shader, the vertex mapping, the blend state or the depth test shows up as a
//! pixel difference rather than as an opinion.
//!
//! It matches D3D11 where it matters for a comparison:
//!
//! - pixel centres are at `(x + 0.5, y + 0.5)` after the viewport transform;
//! - the depth test is `LESS` against a buffer cleared to `1.0`, written on pass,
//!   which is D3D11's default depth-stencil state;
//! - the render target is 8-bit, so each draw blends against the *quantised*
//!   destination and quantises its own result, exactly as one draw per submission
//!   does on the device;
//! - point sampling with wrap addressing, so no filter weighting is involved;
//! - the cut-out discards, it does not blend;
//! - the fog mix is `lerp(fog_colour, colour, fog)` by the interpolated factor.
//!
//! Colours are returned in `[b, g, r, a]` order, the byte order of the
//! `B8G8R8A8_UNORM` render target the test reads back.

use crate::render::page::Class;
use crate::render::vertex::{Settings, Target, Vertex};

/// Alpha the cut-out discards below, the same value the pipeline passes to the
/// shader.
pub const CUTOUT_REFERENCE: f32 = 128.0 / 255.0;

/// What a draw needs beyond the triangle stream: the settings the constant
/// buffer carries, and the page it samples.
struct Context<'a> {
    settings: &'a Settings,
    page: &'a Page,
}

/// A texture page as the pipeline samples it.
#[derive(Debug, Clone)]
pub struct Page {
    pub width: u32,
    pub height: u32,
    /// Texels in `[r, g, b, a]` order, row-major.
    pub texels: Vec<[u8; 4]>,
}

impl Page {
    /// Point-samples the page with wrap addressing.
    #[must_use]
    pub fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        if self.width == 0 || self.height == 0 || self.texels.is_empty() {
            return [1.0, 1.0, 1.0, 1.0];
        }
        let column = (u * self.width as f32).floor() as i64;
        let row = (v * self.height as f32).floor() as i64;
        let column = column.rem_euclid(i64::from(self.width)) as usize;
        let row = row.rem_euclid(i64::from(self.height)) as usize;
        let index = row * self.width as usize + column;
        let texel = self.texels[index.min(self.texels.len() - 1)];
        [
            f32::from(texel[0]) / 255.0,
            f32::from(texel[1]) / 255.0,
            f32::from(texel[2]) / 255.0,
            f32::from(texel[3]) / 255.0,
        ]
    }
}

/// One triangle, in the engine's own vertex form.
#[derive(Debug, Clone, Copy)]
pub struct Triangle(pub [Vertex; 3]);

/// Converts a normalised colour to the render target's byte form, rounding the
/// way a UNORM write does.
#[must_use]
pub fn to_unorm(colour: [f32; 4]) -> [u8; 4] {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
    [
        channel(colour[2]),
        channel(colour[1]),
        channel(colour[0]),
        channel(colour[3]),
    ]
}

fn from_unorm(texel: [u8; 4]) -> [f32; 4] {
    [
        f32::from(texel[2]) / 255.0,
        f32::from(texel[1]) / 255.0,
        f32::from(texel[0]) / 255.0,
        f32::from(texel[3]) / 255.0,
    ]
}

/// Renders `triangles` over `background` and returns the pixels in `[b, g, r, a]`.
///
/// Each triangle carries the class of the page it samples, because that decides
/// both the blend state and whether it writes depth: a cut-out page discards
/// below its alpha reference, draws with blending off and writes depth, a blended
/// page draws `SRC_ALPHA` over `INV_SRC_ALPHA` and leaves depth alone.
#[must_use]
pub fn render(
    width: u32,
    height: u32,
    background: [f32; 4],
    triangles: &[(Triangle, Class)],
    settings: &Settings,
    page: &Page,
) -> Vec<[u8; 4]> {
    let background = to_unorm(background);
    let mut colour = vec![background; (width * height) as usize];
    let mut depth = vec![1.0_f32; (width * height) as usize];

    for (triangle, class) in triangles {
        draw(
            width,
            height,
            &mut colour,
            &mut depth,
            triangle,
            *class,
            &Context { settings, page },
        );
    }
    colour
}

fn draw(
    width: u32,
    height: u32,
    colour: &mut [[u8; 4]],
    depth: &mut [f32],
    triangle: &Triangle,
    class: Class,
    context: &Context<'_>,
) {
    let target = context.settings.target;
    // Screen-space vertices, after the same mapping the vertex shader applies.
    let mut screen = [[0.0_f32; 3]; 3];
    let mut uv = [[0.0_f32; 2]; 3];
    let mut diffuse = [[0.0_f32; 4]; 3];
    let mut fog = [0.0_f32; 3];
    let mut weight = [1.0_f32; 3];
    for (corner, vertex) in triangle.0.iter().enumerate() {
        let clip = target.clip(vertex.x, vertex.y, vertex.z);
        screen[corner] = [
            (clip[0] + 1.0) * 0.5 * width as f32,
            (1.0 - clip[1]) * 0.5 * height as f32,
            clip[2],
        ];
        uv[corner] = vertex.uv0;
        diffuse[corner] = vertex.diffuse_rgba();
        fog[corner] = vertex.fog();
        if vertex.rhw > 0.0 && vertex.rhw < 1e30 {
            weight[corner] = vertex.rhw;
        }
    }

    let [a, b, c] = screen;
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area == 0.0 {
        return;
    }

    let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as u32;
    let max_x = (a[0].max(b[0]).max(c[0]).ceil() as u32).min(width);
    let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as u32;
    let max_y = (a[1].max(b[1]).max(c[1]).ceil() as u32).min(height);

    for y in min_y..max_y {
        for x in min_x..max_x {
            let point = [x as f32 + 0.5, y as f32 + 0.5];
            let first = ((b[0] - point[0]) * (c[1] - point[1])
                - (b[1] - point[1]) * (c[0] - point[0]))
                / area;
            let second = ((c[0] - point[0]) * (a[1] - point[1])
                - (c[1] - point[1]) * (a[0] - point[0]))
                / area;
            let third = 1.0 - first - second;
            if first < 0.0 || second < 0.0 || third < 0.0 {
                continue;
            }

            let index = (y * width + x) as usize;
            let z = first * a[2] + second * b[2] + third * c[2];
            // D3D11's default depth state: LESS, write on pass.
            if z >= depth[index] {
                continue;
            }

            // Hardware depth is linear in screen space; varyings are not.
            // Normalize reciprocal-weighted screen barycentric coordinates.
            let weighted = [first * weight[0], second * weight[1], third * weight[2]];
            let sum = weighted.iter().sum::<f32>();
            let [first, second, third] = weighted.map(|w| w / sum);
            let u = first * uv[0][0] + second * uv[1][0] + third * uv[2][0];
            let v = first * uv[0][1] + second * uv[1][1] + third * uv[2][1];
            let page_colour = context.page.sample(u, v);
            let mut source = [0.0_f32; 4];
            for channel in 0..4 {
                let tint = first * diffuse[0][channel]
                    + second * diffuse[1][channel]
                    + third * diffuse[2][channel];
                source[channel] = (page_colour[channel] * tint).clamp(0.0, 1.0);
            }

            if let Some(reference) = cutout_reference(class)
                && source[3] < reference
            {
                continue;
            }
            if let Some(fog_colour) = context.settings.fog {
                let factor = (first * fog[0] + second * fog[1] + third * fog[2]).clamp(0.0, 1.0);
                for channel in 0..3 {
                    source[channel] =
                        fog_colour[channel] * (1.0 - factor) + source[channel] * factor;
                }
            }

            match class {
                // Blending off: the source replaces the destination outright.
                Class::Cutout => {
                    colour[index] = to_unorm(source);
                    depth[index] = z;
                }
                // Source alpha over inverse source alpha, against the quantised
                // target, leaving the depth buffer alone.
                Class::Blended => {
                    let destination = from_unorm(colour[index]);
                    let alpha = source[3];
                    let mut result = [0.0_f32; 4];
                    for channel in 0..4 {
                        result[channel] =
                            source[channel] * alpha + destination[channel] * (1.0 - alpha);
                    }
                    colour[index] = to_unorm(result);
                }
            }
        }
    }
}

/// The alpha reference a class discards below, or `None` when it never discards.
fn cutout_reference(class: Class) -> Option<f32> {
    match class {
        Class::Cutout => Some(CUTOUT_REFERENCE),
        Class::Blended => None,
    }
}

/// Marks the pixels whose centre lies within one pixel of a triangle edge.
///
/// Coverage on a boundary is the one place where this rasteriser and a D3D11
/// device may legitimately disagree: the device works in 1/256 sub-pixel units
/// and applies the top-left fill rule, so a pixel whose centre falls within a
/// pixel of an edge may be covered on one and not the other. Comparing a frame is
/// therefore done on the pixels this mask leaves out, and the pixel test says so
/// rather than carrying a colour tolerance that would hide a real difference.
#[must_use]
pub fn boundary_mask(
    width: u32,
    height: u32,
    triangles: &[(Triangle, Class)],
    settings: &Settings,
) -> Vec<bool> {
    let mut mask = vec![false; (width * height) as usize];
    let target = settings.target;
    for (triangle, _) in triangles {
        let mut screen = [[0.0_f32; 2]; 3];
        for (corner, vertex) in triangle.0.iter().enumerate() {
            let clip = target.clip(vertex.x, vertex.y, vertex.z);
            screen[corner] = [
                (clip[0] + 1.0) * 0.5 * width as f32,
                (1.0 - clip[1]) * 0.5 * height as f32,
            ];
        }
        let corners = screen;
        let mut edges = [[0.0_f32; 2]; 3];
        for index in 0..3 {
            let from = corners[index];
            let to = corners[(index + 1) % 3];
            edges[index] = [to[0] - from[0], to[1] - from[1]];
        }
        let low = |axis: usize| -> u32 {
            (corners
                .iter()
                .map(|corner| corner[axis])
                .fold(f32::MAX, f32::min)
                .floor()
                - 1.0)
                .max(0.0) as u32
        };
        let high = |axis: usize, limit: u32| -> u32 {
            let reach = corners
                .iter()
                .map(|corner| corner[axis])
                .fold(f32::MIN, f32::max)
                .ceil()
                + 1.0;
            (reach as u32).min(limit)
        };
        let min_x = low(0);
        let max_x = high(0, width);
        let min_y = low(1);
        let max_y = high(1, height);
        for y in min_y..max_y {
            for x in min_x..max_x {
                let point = [x as f32 + 0.5, y as f32 + 0.5];
                let near = (0..3).any(|index| {
                    let from = corners[index];
                    let edge = edges[index];
                    let length = edge[0].hypot(edge[1]);
                    if length == 0.0 {
                        return true;
                    }
                    let to_point = [point[0] - from[0], point[1] - from[1]];
                    (edge[0] * to_point[1] - edge[1] * to_point[0]).abs() / length < 1.0
                });
                if near {
                    mask[(y * width + x) as usize] = true;
                }
            }
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::vertex::{STRIDE_TWO_UV, Vertex};

    fn page() -> Page {
        Page {
            width: 2,
            height: 1,
            texels: vec![[255, 0, 0, 255], [0, 255, 0, 255]],
        }
    }

    /// Writes one little-endian `f32` into a vertex image.
    fn put(bytes: &mut [u8], offset: u32, value: f32) {
        bytes[offset as usize..offset as usize + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn vertex(x: f32, y: f32, z: f32, uv: [f32; 2], diffuse: u32, fog: u8) -> Vertex {
        let mut bytes = vec![0_u8; STRIDE_TWO_UV as usize];
        put(&mut bytes, crate::render::vertex::OFFSET_X, x);
        put(&mut bytes, crate::render::vertex::OFFSET_Y, y);
        put(&mut bytes, crate::render::vertex::OFFSET_Z, z);
        bytes[crate::render::vertex::OFFSET_DIFFUSE as usize..][..4]
            .copy_from_slice(&diffuse.to_le_bytes());
        bytes[crate::render::vertex::OFFSET_SPECULAR as usize..][..4]
            .copy_from_slice(&(u32::from(fog) << 24).to_le_bytes());
        put(&mut bytes, crate::render::vertex::OFFSET_U0, uv[0]);
        put(&mut bytes, crate::render::vertex::OFFSET_V0, uv[1]);
        Vertex::decode(&bytes, STRIDE_TWO_UV).expect("vertex")
    }

    fn settings() -> Settings {
        Settings {
            target: Target::new(8, 8).expect("target"),
            fog: None,
        }
    }

    /// A triangle that covers the whole of an 8 by 8 frame.
    fn full() -> Triangle {
        Triangle([
            vertex(-1.0, -1.0, 0.5, [0.0, 0.5], 0xFFFF_FFFF, 255),
            vertex(9.0, -1.0, 0.5, [1.0, 0.5], 0xFFFF_FFFF, 255),
            vertex(-1.0, 9.0, 0.5, [0.0, 0.5], 0xFFFF_FFFF, 255),
        ])
    }

    #[test]
    fn a_covered_frame_takes_the_page_colour() {
        let pixels = render(
            8,
            8,
            [0.0, 0.0, 0.0, 1.0],
            &[(full(), Class::Cutout)],
            &settings(),
            &page(),
        );
        // The left half of the page is red, the right half green; the UVs run
        // left to right across the frame.
        assert_eq!(pixels[0], [0, 0, 255, 255], "bottom-left is red in BGRA");
        assert_eq!(pixels[7], [0, 255, 0, 255], "bottom-right is green in BGRA");
        // A second row, still inside the triangle, is red as well.
        assert_eq!(
            pixels[9],
            [0, 0, 255, 255],
            "second row left is red in BGRA"
        );
        // The far corner is outside the triangle, so it keeps the background.
        assert_eq!(pixels[63], [0, 0, 0, 255], "outside the triangle");
    }

    #[test]
    fn an_uncovered_frame_keeps_the_background() {
        let pixels = render(8, 8, [0.2, 0.4, 0.6, 1.0], &[], &settings(), &page());
        let expected = to_unorm([0.2, 0.4, 0.6, 1.0]);
        assert!(pixels.iter().all(|pixel| *pixel == expected));
    }

    #[test]
    fn a_nearer_triangle_hides_a_farther_one() {
        let mut behind = full();
        behind.0[0].z = 0.9;
        behind.0[1].z = 0.9;
        behind.0[2].z = 0.9;
        // Drawn in the wrong order: the depth test must still keep the near one.
        let pixels = render(
            8,
            8,
            [0.0, 0.0, 0.0, 1.0],
            &[(full(), Class::Cutout), (behind, Class::Cutout)],
            &settings(),
            &page(),
        );
        assert_eq!(pixels[0], [0, 0, 255, 255], "the near triangle wins");
    }

    #[test]
    fn the_cutout_discards_rather_than_blending() {
        let mut triangle = full();
        for vertex in &mut triangle.0 {
            vertex.diffuse = 0x40_FF_FF_FF;
        }
        let pixels = render(
            8,
            8,
            [0.0, 0.0, 0.0, 1.0],
            &[(triangle, Class::Cutout)],
            &settings(),
            &page(),
        );
        assert!(pixels.iter().all(|pixel| *pixel == [0, 0, 0, 255]));
    }

    #[test]
    fn half_transparency_blends_towards_the_background() {
        let mut triangle = full();
        for vertex in &mut triangle.0 {
            vertex.diffuse = 0x80_FF_FF_FF;
        }
        let pixels = render(
            8,
            8,
            [0.0, 0.0, 1.0, 1.0],
            &[(triangle, Class::Blended)],
            &settings(),
            &page(),
        );
        // Half red over full blue: 128 red, 127 blue.
        let pixel = pixels[0];
        assert!((i32::from(pixel[2]) - 128).abs() <= 1, "{pixel:?}");
        assert!((i32::from(pixel[0]) - 127).abs() <= 1, "{pixel:?}");
    }

    #[test]
    fn fog_pulls_the_colour_towards_the_fog_colour() {
        let mut triangle = full();
        for vertex in &mut triangle.0 {
            // Fog factor 0: fully fogged.
            vertex.specular = 0;
        }
        let fogged = Settings {
            fog: Some([0.0, 0.0, 0.0]),
            ..settings()
        };
        let pixels = render(
            8,
            8,
            [1.0, 1.0, 1.0, 1.0],
            &[(triangle, Class::Cutout)],
            &fogged,
            &page(),
        );
        assert_eq!(pixels[0], [0, 0, 0, 255], "fog colour replaces the surface");
    }

    #[test]
    fn texture_coordinates_wrap_instead_of_clamping() {
        let page = Page {
            width: 2,
            height: 1,
            texels: vec![[255, 0, 0, 255], [0, 0, 255, 255]],
        };
        // The address repeats with period 1: u = 1.25 has the phase of 0.25 and
        // u = 0.75 belongs to the second texel.
        assert_eq!(page.sample(0.25, 0.5), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(page.sample(0.75, 0.5), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(page.sample(1.25, 0.5), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(page.sample(-0.75, 0.5), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(page.sample(-0.25, 0.5), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn an_empty_page_samples_white() {
        let empty = Page {
            width: 0,
            height: 0,
            texels: Vec::new(),
        };
        assert_eq!(empty.sample(0.5, 0.5), [1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn unorm_conversion_rounds_and_swaps_to_bgra() {
        assert_eq!(to_unorm([1.0, 0.0, 0.0, 1.0]), [0, 0, 255, 255]);
        assert_eq!(to_unorm([0.0, 1.0, 0.0, 1.0]), [0, 255, 0, 255]);
        assert_eq!(to_unorm([2.0, -1.0, 0.5, 1.0]), [128, 0, 255, 255]);
    }
}

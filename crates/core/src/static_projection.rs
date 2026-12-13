//! Independent projection for the verified straight-through static path.
//! Never selects a view or authorizes replacing a native draw on its own.

/// Projection coefficients before deriving a D3D clip matrix. The affine
/// transform's input is a row vector and its last column must be [0,0,0,1].
#[derive(Clone, Copy, Debug)]
pub struct StaticProjection {
    camera: [[f32; 4]; 4],
    scale: [f32; 3],
    center: [f32; 3],
    depth_bias: f32,
}

impl StaticProjection {
    pub fn new(
        camera: [[f32; 4]; 4],
        scale: [f32; 3],
        center: [f32; 3],
        depth_bias: f32,
    ) -> Option<Self> {
        (camera.map(|r| r[3]) == [0.0, 0.0, 0.0, 1.0]
            && camera
                .iter()
                .flatten()
                .chain(&scale)
                .chain(&center)
                .chain([&depth_bias])
                .all(|x| x.is_finite())
            && scale[0] != 0.0
            && scale[1] != 0.0
            && scale[2] > 0.0
            && center[2] < 0.0)
            .then_some(Self {
                camera,
                scale,
                center,
                depth_bias,
            })
    }

    fn eye(self, world: [f32; 4]) -> Option<[f64; 3]> {
        if world[3] != 1.0 || !world.iter().all(|v| v.is_finite()) {
            return None;
        }
        let eye = std::array::from_fn(|i| {
            (0..4)
                .map(|j| f64::from(world[j]) * f64::from(self.camera[j][i]))
                .sum()
        });
        Some(eye)
    }

    /// Screen coordinates, native post-divide depth and reciprocal weight.
    /// No clipping, saturation, rasterization, or hidden extra Z bias here.
    pub fn staged(self, world: [f32; 4]) -> Option<[f64; 4]> {
        let [x, y, z] = self.eye(world)?;
        if z <= 0.0 {
            return None;
        }
        let w = 1.0 / z;
        let [sx, sy, sz] = self.scale.map(f64::from);
        let [cx, cy, cz] = self.center.map(f64::from);
        Some([
            x * sx * w + cx,
            y * sy * w + cy,
            sz + cz * w + f64::from(self.depth_bias),
            w,
        ])
    }

    /// D3D11 homogeneous clip transform as rows multiplying a column
    /// vector. Uses the logical full target size, not the mirror dimensions.
    /// It is for the verified unclipped path only; native passes can have
    /// additional clipping rules, viewport state and depth bias.
    pub fn clip_rows(self, width: u32, height: u32) -> Option<[[f32; 4]; 4]> {
        if width == 0 || height == 0 {
            return None;
        }
        let inv_x = 2.0 / f64::from(width);
        let inv_y = 2.0 / f64::from(height);
        let [sx, sy, sz] = self.scale.map(f64::from);
        let [cx, cy, cz] = self.center.map(f64::from);
        let rows: [[f32; 4]; 4] = std::array::from_fn(|i| {
            let [x, y, z, one] = self.camera[i].map(f64::from);
            [
                (x * sx * inv_x + z * ((cx + 0.5) * inv_x - 1.0)) as f32,
                (-y * sy * inv_y + z * (1.0 - (cy + 0.5) * inv_y)) as f32,
                (z * (sz + f64::from(self.depth_bias)) + one * cz) as f32,
                z as f32,
            ]
        });
        let rows = std::array::from_fn(|i| std::array::from_fn(|j| rows[j][i]));
        rows.iter().flatten().all(|f| f.is_finite()).then_some(rows)
    }
    /// Derive the independent camera volume for an absolute sub-rectangle
    /// on the full render target. In particular, a mirror scissor is not a
    /// new viewport. The returned planes are for a conservative admission
    /// test, not a replacement for the game's outcodes.
    pub fn interior_for_rect(
        self,
        width: u32,
        height: u32,
        rect: [u32; 4],
    ) -> Option<crate::visibility::Frustum> {
        let [l, t, r, b] = rect;
        if l >= r || t >= b || r > width || b > height {
            return None;
        }
        let [x, y, z, w] = self.clip_rows(width, height)?;
        let fx = f64::from(width) / f64::from(r - l);
        let fy = f64::from(height) / f64::from(b - t);
        let cx = (f64::from(width) - f64::from(l) - f64::from(r)) / f64::from(r - l);
        let cy = (f64::from(t) + f64::from(b) - f64::from(height)) / f64::from(b - t);
        let x = std::array::from_fn(|i| (f64::from(x[i]) * fx + f64::from(w[i]) * cx) as f32);
        let y = std::array::from_fn(|i| (f64::from(y[i]) * fy + f64::from(w[i]) * cy) as f32);
        crate::visibility::Frustum::from_d3d_world_to_clip([x, y, z, w])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: [[f32; 4]; 4] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];

    #[test]
    fn mirror_clip_is_an_absolute_subset_of_the_same_target() {
        use crate::visibility::Bounds;
        let view = StaticProjection::new(ID, [50.0, 50.0, 1.0], [49.5, 49.5, -0.1], 0.0).unwrap();
        let full = view.interior_for_rect(100, 100, [0, 0, 100, 100]).unwrap();
        let mirror = view.interior_for_rect(100, 100, [30, 0, 70, 30]).unwrap();
        let at = |x, y| Bounds::new([x, y, 4.0], [x, y, 4.0]).unwrap();
        assert!(mirror.contains(at(0.0, -2.0)));
        assert!(mirror.contains(at(1.0, -3.0)));
        assert!(full.contains(at(0.0, 0.0)));
        assert!(mirror.excludes(Some(at(0.0, 0.0))));
        assert!(!mirror.contains(at(1.6, -2.0))); // boundary stays native
        assert!(mirror.excludes(Some(at(-3.0, -2.0))));
        assert!(view.interior_for_rect(100, 100, [30, 0, 101, 30]).is_none());
    }

    #[test]
    fn homogeneous_matrix_matches_the_screen_path_in_two_independent_passes() {
        let mut mirror = ID;
        mirror[0][0] = -1.0;
        mirror[3][0] = 3.75;
        mirror[3][1] = -1.5;
        let world = [2.5, 1.0, 11.0, 1.0];
        let main = StaticProjection::new(ID, [1280.0, 720.0, 1.001], [1280.01, 720.01, -0.15], 0.0)
            .unwrap();
        let mirror =
            StaticProjection::new(mirror, [360.1, 126.0, 1.002], [1278.5, 126.01, -1.0], 0.002)
                .unwrap();
        assert_ne!(main.staged(world), mirror.staged(world));
        for pass in [main, mirror] {
            let [x, y, z, w] = pass.staged(world).unwrap();
            let wanted = [
                (x + 0.5) * 2.0 / 2560.0 - 1.0,
                1.0 - (y + 0.5) * 2.0 / 1440.0,
                z,
            ];
            let matrix = pass.clip_rows(2560, 1440).unwrap();
            let point = matrix.map(|r| {
                r.iter()
                    .zip(world)
                    .map(|(&a, b)| f64::from(a) * f64::from(b))
                    .sum::<f64>()
            });
            assert!((1.0 / point[3] - w).abs() < 1e-10);
            for (i, v) in wanted.into_iter().enumerate() {
                assert!((point[i] / point[3] - v).abs() < 1e-7);
            }
        }
        assert!(main.staged([0.0, 0.0, 0.0, 1.0]).is_none());
        assert!(main.staged([0.0, 0.0, 10.0, 0.0]).is_none());
        assert!(main.clip_rows(0, 1440).is_none());
    }
}

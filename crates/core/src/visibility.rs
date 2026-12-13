//! Conservative world-space bounds test for an independently captured view.
//!
//! Use a separate verified world-to-clip matrix for each pass. This does not
//! classify a draw as track geometry or decide which camera a draw belongs to.

/// Finite world-space bounds of an immutable geometry block.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    min: [f32; 3],
    max: [f32; 3],
}

impl Bounds {
    /// Refuses invalid bounds instead of permitting a visibility rejection.
    #[must_use]
    pub fn new(min: [f32; 3], max: [f32; 3]) -> Option<Self> {
        (0..3)
            .all(|i| min[i].is_finite() && max[i].is_finite() && min[i] <= max[i])
            .then_some(Self { min, max })
    }
}

/// Six homogeneous D3D clip half-spaces, prepared once per view.
#[derive(Clone, Copy, Debug)]
pub struct Frustum {
    planes: [Plane; 6],
}

#[derive(Clone, Copy, Debug)]
struct Plane {
    equation: [f64; 4],
    magnitude: [f64; 4],
}

impl Plane {
    fn new(a: [f32; 4], b: [f32; 4], sign: f64) -> Self {
        Self {
            equation: std::array::from_fn(|i| f64::from(a[i]) + sign * f64::from(b[i])),
            magnitude: std::array::from_fn(|i| f64::from(a[i].abs()) + f64::from(b[i].abs())),
        }
    }

    fn extremes(self, bounds: Bounds) -> (f64, f64, f64) {
        let mut lower = self.equation[3];
        let mut upper = lower;
        let mut magnitude = self.magnitude[3];
        for i in 0..3 {
            let coefficient = self.equation[i];
            let endpoints = [bounds.min[i], bounds.max[i]].map(|x| coefficient * f64::from(x));
            lower += endpoints[0].min(endpoints[1]);
            upper += endpoints[0].max(endpoints[1]);
            magnitude +=
                self.magnitude[i] * f64::from(bounds.max[i].abs().max(bounds.min[i].abs()));
        }
        // Keep boundary blocks native. Include cancellation in the original
        // f32 products, not just error in the f64 plane evaluation.
        (lower, upper, 32.0 * f64::from(f32::EPSILON) * magnitude)
    }

    fn excludes(self, bounds: Bounds) -> bool {
        let (_, upper, margin) = self.extremes(bounds);
        upper < -margin
    }

    fn contains(self, bounds: Bounds) -> bool {
        let (lower, _, margin) = self.extremes(bounds);
        lower > margin
    }
}

impl Frustum {
    /// Constructs planes for a row-major matrix multiplying a column vector
    /// (x, y, z, 1). The D3D volume is -w <= x,y <= w and 0 <= z <= w.
    ///
    /// The caller must independently verify matrix provenance and pass lifetime.
    /// Use the original renderer if the current pass cannot be identified.
    #[must_use]
    pub fn from_d3d_world_to_clip(rows: [[f32; 4]; 4]) -> Option<Self> {
        if rows.iter().flatten().any(|value| !value.is_finite())
            || rows[3].iter().all(|value| *value == 0.0)
        {
            return None;
        }
        let [x, y, z, w] = rows;
        let planes = [
            Plane::new(w, x, 1.0),
            Plane::new(w, x, -1.0),
            Plane::new(w, y, 1.0),
            Plane::new(w, y, -1.0),
            Plane::new(z, [0.0; 4], 1.0),
            Plane::new(w, z, -1.0),
        ];
        // Infinite far projections can yield an always-inside plane, which
        // is harmless. An always-outside plane is not a usable camera.
        if planes.iter().any(|plane| {
            let [x, y, z, offset] = plane.equation;
            x == 0.0 && y == 0.0 && z == 0.0 && offset < 0.0
        }) {
            return None;
        }
        Some(Self { planes })
    }

    /// Prove every vertex of a box is strictly inside the six half-spaces.
    /// This is deliberately not the inverse of `excludes`: intersecting,
    /// touching and numerically uncertain groups remain on the native path.
    /// Both depth planes must be positive, which also proves positive W.
    #[must_use]
    pub fn contains(&self, bounds: Bounds) -> bool {
        self.planes.iter().all(|plane| plane.contains(bounds))
    }

    /// True only when an entire verified block is beyond a single plane.
    /// Unknown bounds remain eligible for rendering.
    #[must_use]
    pub fn excludes(&self, bounds: Option<Bounds>) -> bool {
        bounds.is_some_and(|bounds| self.planes.iter().any(|plane| plane.excludes(bounds)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: [[f32; 4]; 4] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];

    #[test]
    fn only_a_strictly_interior_box_is_a_straight_through_candidate() {
        let f = Frustum::from_d3d_world_to_clip(IDENTITY).unwrap();
        let bounds = |min, max| Bounds::new(min, max).unwrap();
        assert!(f.contains(bounds([-0.8, -0.5, 0.1], [0.9, 0.5, 0.9])));
        for b in [
            bounds([-1.0, -0.5, 0.1], [0.3, 0.5, 0.9]),
            bounds([0.3, -0.5, 0.1], [1.1, 0.5, 0.9]),
            bounds([-0.8, -0.5, -0.1], [0.9, 0.5, 0.9]),
            bounds([-0.8, -0.5, 0.1], [0.9, 0.5, 1.0 - f32::EPSILON]),
        ] {
            assert!(!f.contains(b));
            assert!(!f.excludes(Some(b)));
        }
    }

    #[test]
    fn rejects_bounds_wholly_outside_each_d3d_plane() {
        let view = Frustum::from_d3d_world_to_clip(IDENTITY).unwrap();
        for point in [
            [-2.0, 0.0, 0.5],
            [2.0, 0.0, 0.5],
            [0.0, -2.0, 0.5],
            [0.0, 2.0, 0.5],
            [0.0, 0.0, -0.5],
            [0.0, 0.0, 1.5],
        ] {
            assert!(view.excludes(Bounds::new(point, point)));
        }
        assert!(!view.excludes(Bounds::new([-0.5, -0.5, 0.0], [0.5, 0.5, 1.0])));
    }

    #[test]
    fn keeps_intersections_and_blocks_touching_the_boundary() {
        let view = Frustum::from_d3d_world_to_clip(IDENTITY).unwrap();
        assert!(!view.excludes(Bounds::new([-2.0, 0.0, 0.25], [2.0, 0.0, 0.75])));
        assert!(!view.excludes(Bounds::new([1.0, 0.0, 0.5], [2.0, 0.0, 0.5])));
        assert!(!view.excludes(Bounds::new([0.0, 0.0, -2.0], [0.0, 0.0, 0.0])));
    }

    #[test]
    fn main_and_mirror_views_decide_independently() {
        let mut mirror_matrix = IDENTITY;
        mirror_matrix[0][0] = -1.0;
        mirror_matrix[2] = [0.0, 0.0, -1.0, 0.0];
        let main = Frustum::from_d3d_world_to_clip(IDENTITY).unwrap();
        let mirror = Frustum::from_d3d_world_to_clip(mirror_matrix).unwrap();
        let front = Bounds::new([-0.1, -0.1, 0.2], [0.1, 0.1, 0.8]);
        let rear = Bounds::new([-0.1, -0.1, -0.8], [0.1, 0.1, -0.2]);
        assert!(!main.excludes(front));
        assert!(mirror.excludes(front));
        assert!(main.excludes(rear));
        assert!(!mirror.excludes(rear));
    }

    #[test]
    fn clips_in_homogeneous_coordinates_without_dividing_by_w() {
        let projection = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, -0.1],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let view = Frustum::from_d3d_world_to_clip(projection).unwrap();
        assert!(view.excludes(Bounds::new([-0.1, 0.0, -2.0], [0.1, 0.0, -1.0])));
        assert!(view.excludes(Bounds::new([3.0, 0.0, 1.0], [4.0, 0.0, 2.0])));
        assert!(!view.excludes(Bounds::new([1.0, 0.0, 1.0], [2.0, 0.0, 2.0])));
        assert!(!view.excludes(Bounds::new([-0.1, 0.0, 0.0], [0.1, 0.0, 0.5])));
    }

    #[test]
    fn invalid_inputs_do_not_hide_geometry() {
        assert!(Frustum::from_d3d_world_to_clip([[0.0; 4]; 4]).is_none());
        let mut invalid = IDENTITY;
        invalid[0][0] = f32::NAN;
        assert!(Frustum::from_d3d_world_to_clip(invalid).is_none());
        let view = Frustum::from_d3d_world_to_clip(IDENTITY).unwrap();
        assert!(!view.excludes(Bounds::new([1.0; 3], [0.0; 3])));
        assert!(!view.excludes(Bounds::new([0.0; 3], [f32::INFINITY; 3])));
    }
}

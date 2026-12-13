//! Build a draw from verified static CRP indices and freshly projected
//! vertices. Projection/lighting stay with the caller; never share them
//! between cameras or across frames.

#[cfg(test)]
use nfs5_custom_tracks_core::track_primitives::Corner;
use nfs5_custom_tracks_core::track_primitives::IndexedGroup;

#[cfg(test)]
use super::{calls::Batch, vertex};

/// Reuses complete vertices within one primitive group. No triangle is
/// omitted or reordered. Reject before calling the projector for structurally
/// invalid input; the caller must keep the original draw on any rejection.
#[cfg(test)]
pub(super) fn project_group(
    group: &IndexedGroup,
    mut project: impl FnMut(Corner) -> Option<[u8; 32]>,
) -> Option<Batch> {
    if group.corners.is_empty()
        || group.corners.len() > u16::MAX as usize
        || group.indices.is_empty()
        || !group.indices.len().is_multiple_of(3)
        || group
            .indices
            .iter()
            .any(|&i| usize::from(i) >= group.corners.len())
    {
        return None;
    }
    let mut vertices = Vec::with_capacity(group.corners.len() * 32);
    for &corner in &group.corners {
        let v = project(corner)?;
        let decoded = vertex::Vertex::decode(&v, vertex::STRIDE_ONE_UV)?;
        let word = |at: usize| f32::from_le_bytes(v[at..at + 4].try_into().unwrap());
        if ![
            decoded.x,
            decoded.y,
            decoded.z,
            word(vertex::OFFSET_RHW as usize),
            decoded.uv0[0],
            decoded.uv0[1],
        ]
        .iter()
        .all(|v| v.is_finite())
        {
            return None;
        }
        vertices.extend_from_slice(&v);
    }
    Some(Batch {
        vertices,
        stride: vertex::STRIDE_ONE_UV,
        indices: group.indices.iter().map(|&i| u32::from(i)).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn group() -> IndexedGroup {
        IndexedGroup {
            corners: vec![
                Corner {
                    position: 0,
                    uv: 0,
                    diffuse: 1,
                },
                Corner {
                    position: 16,
                    uv: 8,
                    diffuse: 2,
                },
                Corner {
                    position: 32,
                    uv: 8,
                    diffuse: 3,
                },
                Corner {
                    position: 0,
                    uv: 16,
                    diffuse: 4,
                },
            ],
            indices: vec![0, 1, 2, 2, 1, 3],
            min: [0.0; 3],
            max: [1.0; 3],
        }
    }

    #[test]
    fn always_projects_unique_corners_again_for_another_view() {
        let g = group();
        let mut calls = Vec::new();
        let mut build = |view| {
            project_group(&g, |c| {
                calls.push((view, c));
                let mut packed = [0; 32];
                packed[0] = view;
                packed[16..20].copy_from_slice(&c.diffuse.to_le_bytes());
                Some(packed)
            })
            .unwrap()
        };
        let main = build(1);
        let mirror = build(2);
        assert_eq!(calls.len(), 8);
        assert_eq!(main.indices, &[0, 1, 2, 2, 1, 3]);
        assert_eq!(mirror.indices, main.indices);
        assert_eq!(main.vertices.len(), 128);
        assert_eq!(mirror.vertices.len(), 128);
        assert_eq!(main.vertices[0], 1);
        assert_eq!(mirror.vertices[0], 2);
    }

    #[test]
    fn rejects_bad_indices_without_projecting_and_bad_projection_without_batch() {
        let mut g = group();
        g.indices[5] = 4;
        assert!(project_group(&g, |_| panic!("invalid index reached projection")).is_none());
        g.indices[5] = 3;
        assert!(project_group(&g, |_| None).is_none());
        assert!(project_group(&g, |_| Some([255; 32])).is_none());
    }
}

/// Prepared once while reading the package. Verify the proposed order
/// against native packed attributes without hashing in the render loop.
#[derive(Debug)]
pub(super) struct CachedRemap {
    first: Vec<usize>,
    corner: Vec<u16>,
}

impl CachedRemap {
    pub(super) fn new(g: &IndexedGroup) -> Option<Self> {
        if g.indices.is_empty() || !g.indices.len().is_multiple_of(3) || g.corners.is_empty() {
            return None;
        }
        let mut first = vec![usize::MAX; g.corners.len()];
        for (i, &local) in g.indices.iter().enumerate() {
            let at = first.get_mut(usize::from(local))?;
            if *at == usize::MAX {
                *at = i;
            }
        }
        if first.contains(&usize::MAX) {
            return None;
        }
        Some(Self {
            first,
            corner: g.indices.clone(),
        })
    }

    /// The caller supplies the complete straight-through native index list
    /// and vertex image for exactly this draw; offset/clip ambiguity is a
    /// caller-side refusal. All validation happens before anything is written.
    fn verify<const N: usize>(&self, packed: &[[u32; N]], native: &[i32]) -> bool {
        packed.len() == self.corner.len()
            && native.len() == self.corner.len()
            && native
                .iter()
                .enumerate()
                .all(|(i, &v)| i32::try_from(i).ok() == Some(v))
            && packed.iter().zip(&self.corner).all(|(row, &k)| {
                let first = self.first[usize::from(k)];
                row == &packed[first]
            })
    }

    /// Pack a proven straight-through mesh to the original DX11 queue format.
    /// No shader or state change. Reject without partial writes.
    pub(super) fn write_native(
        &self,
        expanded: &[[u32; 8]],
        native: &[i32],
        bias: f32,
        white: bool,
        base: usize,
        output: (&mut [[u32; 10]], &mut [u16]),
    ) -> Option<(usize, usize)> {
        let (vertices, indices) = output;
        let v = self.first.len();
        let n = self.corner.len();
        if v >= n
            || vertices.len() < v
            || indices.len() < n
            || base.checked_add(v)? > usize::from(u16::MAX) + 1
            || !bias.is_finite()
            || bias.abs() > 2.0
            || !self.verify(expanded, native)
            || self.first.iter().any(|&i| {
                let z = f32::from_bits(expanded[i][2]);
                !z.is_finite() || z.abs() > 16.0
            })
        {
            return None;
        }
        for (&source, row) in self.first.iter().zip(vertices) {
            row[..8].copy_from_slice(&expanded[source]);
            row[8..].fill(0);
            row[2] = (f32::from_bits(row[2]) + bias).to_bits();
            if white {
                row[4] = u32::MAX;
            }
        }
        for (&k, idx) in self.corner.iter().zip(indices) {
            *idx = (base + usize::from(k)) as u16;
        }
        Some((v, n))
    }
}

#[test]
fn remap_refuses_clipped_reordered_and_material_changed_vertices() {
    let corners = (0..3)
        .map(|i| Corner {
            position: 16 * i,
            uv: 8 * i,
            diffuse: u32::MAX,
        })
        .collect();
    let g = IndexedGroup {
        corners,
        indices: vec![0, 1, 2, 0, 2, 1],
        min: [0.; 3],
        max: [1.; 3],
    };
    let remap = CachedRemap::new(&g).unwrap();
    let original = [[1; 8], [2; 8], [3; 8], [1; 8], [3; 8], [2; 8]];
    assert!(remap.verify(&original, &[0, 1, 2, 3, 4, 5]));
    assert!(!remap.verify(&original[..3], &[0, 1, 2]));
    assert!(!remap.verify(&original, &[0, 1, 2, 3, 5, 4]));
    let mut different = original;
    different[4][5] ^= 0x1000_0000;
    assert!(!remap.verify(&different, &[0, 1, 2, 3, 4, 5]));

    let mut compact = [[7; 10]; 6];
    let mut compact_indices = [71; 6];
    let order = [0, 1, 2, 3, 4, 5];
    assert!(
        remap
            .write_native(
                &different,
                &order,
                0.25,
                true,
                129,
                (&mut compact, &mut compact_indices)
            )
            .is_none()
    );
    assert_eq!(compact, [[7; 10]; 6]);
    assert_eq!(compact_indices, [71; 6]);
    assert_eq!(
        remap.write_native(
            &original,
            &order,
            0.25,
            true,
            129,
            (&mut compact, &mut compact_indices)
        ),
        Some((3, 6))
    );
    let mut baseline = [[0; 10]; 6];
    let mut baseline_indices = [0; 6];
    let state = super::native_append::AppendState {
        words: 8,
        depth_bias: 0.25,
        force_white: true,
        fog_table: None,
    };
    super::native_append::append(
        original.as_flattened(),
        &order,
        state,
        &mut baseline,
        &mut baseline_indices,
        129,
    )
    .unwrap();
    for (&compact_index, row) in compact_indices.iter().zip(baseline) {
        assert_eq!(compact[usize::from(compact_index) - 129], row);
    }
    assert_eq!(compact[3..], [[7; 10]; 3]);
}

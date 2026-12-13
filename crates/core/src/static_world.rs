//! Prepare immutable world geometry before any camera or driver work.
//! Only index and decode here. A matching range alone never authorizes
//! the engine to skip a draw: per-pass state and projection need proof.

use std::ops::Range;

use crate::{
    track_primitives::{PackageGroup, PackageGroups},
    visibility::Bounds,
};

/// Raw source words preserve signed zero, channel order and the fourth
/// position word. Their shader interpretation is a separate contract.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StaticVertex {
    pub position: [u32; 4],
    pub uv: [u32; 2],
    pub diffuse: u32,
}

#[derive(Clone, Debug)]
pub struct DrawRange {
    vertices: Range<usize>,
    indices: Range<usize>,
    pub bounds: Bounds,
}

impl DrawRange {
    /// Local 16-bit indices use the first vertex as the base vertex.
    pub fn ranges(&self) -> (Range<usize>, Range<usize>) {
        (self.vertices.clone(), self.indices.clone())
    }
}

/// A geometric forecast only. In particular, a group fully inside the
/// volume may still be rejected by the native renderer for other reasons.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GroupVisibility {
    Interior(usize),
    Exterior,
    Boundary,
}

/// One owned, immutable CPU image for upload. It holds no projected
/// vertices, engine pointers, driver state, textures or camera data.
#[derive(Debug)]
pub struct StaticWorld {
    generation: u64,
    vertices: Vec<StaticVertex>,
    indices: Vec<u16>,
    draws: Vec<DrawEntry>,
}

#[derive(Debug)]
struct DrawEntry {
    source: [usize; 2],
    range: DrawRange,
}

fn words<const N: usize>(file: &[u8], offset: usize) -> Option<[u32; N]> {
    let source = file.get(offset..offset.checked_add(N * 4)?)?;
    Some(std::array::from_fn(|i| {
        u32::from_le_bytes(source[i * 4..i * 4 + 4].try_into().unwrap())
    }))
}

impl StaticWorld {
    /// Call while preparing a verified mapping, outside the render loop.
    /// The one-UV layout without a normal stream is the only candidate for
    /// now; refuse everything whose lighting contract is not understood.
    pub fn prepare(generation: u64, file: &[u8]) -> Option<Self> {
        const MAX_GPU_BYTES: usize = 64 * 1024 * 1024;
        if generation == 0 {
            return None;
        }
        let source = PackageGroups::parse(file)?;
        let supported = |group: &PackageGroup| {
            group
                .primitive_offset
                .checked_add(4)
                .and_then(|end| file.get(group.primitive_offset..end))
                == Some(&[3, 0, 2, 2])
        };
        let eligible = || source.draw_sources().filter(|(_, group)| supported(group));
        let (vn, ix) = eligible().try_fold((0usize, 0usize), |(vn, ix), (_, group)| {
            Some((
                vn.checked_add(group.geometry.corners.len())?,
                ix.checked_add(group.geometry.indices.len())?,
            ))
        })?;
        let bytes = vn
            .checked_mul(size_of::<StaticVertex>())?
            .checked_add(ix.checked_mul(size_of::<u16>())?)?;
        if bytes == 0 || bytes > MAX_GPU_BYTES {
            return None;
        }

        let mut vertices = Vec::with_capacity(vn);
        let mut indices = Vec::with_capacity(ix);
        let mut draws = Vec::new();
        for (source, group) in eligible() {
            let at = vertices.len();
            let start = indices.len();
            for c in &group.geometry.corners {
                vertices.push(StaticVertex {
                    position: words(file, group.position_start.checked_add(c.position)?)?,
                    uv: words(file, group.uv_start.checked_add(c.uv)?)?,
                    diffuse: c.diffuse,
                });
            }
            indices.extend_from_slice(&group.geometry.indices);
            let range = DrawRange {
                vertices: at..vertices.len(),
                indices: start..indices.len(),
                bounds: Bounds::new(group.geometry.min, group.geometry.max)?,
            };
            draws.push(DrawEntry { source, range });
        }
        Some(Self {
            generation,
            vertices,
            indices,
            draws,
        })
    }

    pub fn vertices(&self) -> &[StaticVertex] {
        &self.vertices
    }

    pub fn indices(&self) -> &[u16] {
        &self.indices
    }

    pub fn len(&self) -> usize {
        self.draws.len()
    }

    pub fn is_empty(&self) -> bool {
        self.draws.is_empty()
    }

    fn range(&self, generation: u64, source: [usize; 2]) -> Option<&DrawRange> {
        if generation != self.generation {
            return None;
        }
        let index = self
            .draws
            .binary_search_by_key(&source, |e| e.source)
            .ok()?;
        Some(&self.draws[index].range)
    }

    /// Identify a group before its native corner count exists. Unknown
    /// ownership and unsupported layouts are not visibility decisions.
    pub fn classify(
        &self,
        generation: u64,
        diffuse: usize,
        uv: usize,
        pass: &crate::visibility::Frustum,
    ) -> Option<GroupVisibility> {
        let range = self.range(generation, [diffuse, uv])?;
        Some(if pass.contains(range.bounds) {
            GroupVisibility::Interior(range.indices.len())
        } else if pass.excludes(Some(range.bounds)) {
            GroupVisibility::Exterior
        } else {
            GroupVisibility::Boundary
        })
    }

    /// The caller verifies the two offsets came from one live mapping.
    /// This deliberately refuses stale generations, partial draws and
    /// ambiguous groups. It does not expose a live suppression operation.
    pub fn candidate(
        &self,
        generation: u64,
        diffuse: usize,
        uv: usize,
        corners: usize,
    ) -> Option<&DrawRange> {
        let range = self.range(generation, [diffuse, uv])?;
        (range.indices.len() == corners).then_some(range)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_primitives::tests::fixture_package;

    #[test]
    fn decodes_source_and_preserves_order_seams_and_generation() {
        let mut file = fixture_package();
        file[144 + 24..144 + 28].copy_from_slice(&(-0.25f32).to_le_bytes());
        file[176 + 20..176 + 24].copy_from_slice(&0xff00ff00u32.to_le_bytes());
        let world = StaticWorld::prepare(7, &file).unwrap();
        let (vertices, indices) = world.candidate(7, 176, 144, 6).unwrap().ranges();
        let v = &world.vertices()[vertices];
        let i = &world.indices()[indices];
        assert_eq!(i, [0, 1, 2, 3, 2, 4]);
        assert_eq!(v[0].position, v[3].position);
        assert_eq!(v[3].uv, [(-0.25f32).to_bits(), 0]);
        assert_eq!(v[4].diffuse, 0xff00ff00);
        for (generation, d, t, n) in [(6, 176, 144, 6), (7, 180, 144, 6), (7, 176, 144, 3)] {
            assert!(world.candidate(generation, d, t, n).is_none());
        }
        assert!(StaticWorld::prepare(0, &file).is_none());
    }

    #[test]
    fn pre_projection_candidate_refuses_touching_geometry_and_stale_views() {
        let file = fixture_package();
        let world = StaticWorld::prepare(7, &file).unwrap();
        let group = world.candidate(7, 176, 144, 6).unwrap();
        assert_eq!(group.ranges().1.len(), 6);

        // A broad synthetic view puts the whole group inside. The
        // alternative maps every point onto the near boundary.
        let view = |z| {
            crate::visibility::Frustum::from_d3d_world_to_clip([
                [0.01, 0.0, 0.0, 0.0],
                [0.0, 0.01, 0.0, 0.0],
                [0.0, 0.0, 0.01, z],
                [0.0, 0.0, 0.0, 1.0],
            ])
            .unwrap()
        };
        let inside = view(0.5);
        assert_eq!(
            world.classify(7, 176, 144, &inside),
            Some(GroupVisibility::Interior(6)),
        );
        assert_eq!(world.classify(6, 176, 144, &inside), None);
        assert_eq!(world.classify(7, 180, 144, &inside), None);
        assert_eq!(
            world.classify(7, 176, 144, &view(0.0)),
            Some(GroupVisibility::Boundary),
        );
        assert_eq!(
            world.classify(7, 176, 144, &view(-0.1)),
            Some(GroupVisibility::Exterior),
        );
    }

    #[test]
    #[ignore = "requires an independently captured local track CRP"]
    fn prepare_reference_world() {
        let path = std::env::var_os("NFS5_REFERENCE_CRP").expect("NFS5_REFERENCE_CRP");
        let file = std::fs::read(path).unwrap();
        let world = StaticWorld::prepare(1, &file).unwrap();
        let package = PackageGroups::parse(&file).unwrap();
        let wanted = package
            .draw_sources()
            .filter(|(_, group)| file[group.primitive_offset..].starts_with(&[3, 0, 2, 2]))
            .collect::<Vec<_>>();
        assert_eq!(world.len(), wanted.len());
        let mut vertices = 0;
        let mut corners = 0;
        for (entry, (source, group)) in world.draws.iter().zip(wanted) {
            assert_eq!(entry.source, source);
            let (v, i) = entry.range.ranges();
            assert_eq!(&world.indices()[i.clone()], group.geometry.indices);
            assert!(std::ptr::eq(
                world.candidate(1, source[0], source[1], i.len()).unwrap(),
                &entry.range,
            ));
            assert_eq!(v.start, vertices);
            assert_eq!(i.start, corners);
            assert!(
                world.indices()[i.clone()]
                    .iter()
                    .all(|&x| usize::from(x) < v.len())
            );
            vertices = v.end;
            corners = i.end;
        }
        assert_eq!(world.vertices().len(), vertices);
        assert_eq!(world.indices().len(), corners);
        eprintln!(
            "world groups={} vertices={vertices} corners={corners} upload_bytes={}",
            world.len(),
            vertices * size_of::<StaticVertex>() + corners * size_of::<u16>()
        );
    }
}

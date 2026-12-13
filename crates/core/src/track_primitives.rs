//! Offline reconstruction of the observed indexed triangle-list records.
//! This is not a render hook. Group membership is not proof of draw ownership.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Corner {
    pub position: usize,
    pub uv: usize,
    pub diffuse: u32,
}

#[derive(Debug)]
pub struct IndexedGroup {
    pub corners: Vec<Corner>,
    pub indices: Vec<u16>,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

fn word(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn stream(bytes: &[u8], offset: usize, len: usize, stride: usize) -> Option<&[u8]> {
    if !offset.is_multiple_of(stride) || !len.is_multiple_of(stride) || len == 0 {
        return None;
    }
    bytes.get(offset..offset.checked_add(len)?)
}

impl IndexedGroup {
    /// Decode only the observed three- and four-stream variants. Input streams
    /// must come from the same article. The four-stream variant references an
    /// additional stream: validate it, but do not claim lighting equivalence.
    pub fn parse(
        pr: &[u8],
        count: usize,
        positions: &[u8],
        uvs: &[u8],
        diffuse: &[u8],
        normals: Option<&[u8]>,
    ) -> Option<Self> {
        let header: usize = match pr.get(..4)? {
            [3, 0, 2, 2] => 112,
            [3, 0, 0, 2] => 128,
            _ => return None,
        };
        // This layout uses two arrays of u8 indices, not one u16 array.
        // Bound memory use for an untrusted package. Unknown larger variants
        // are left to the original path.
        if !(3..=4096).contains(&count)
            || !count.is_multiple_of(3)
            || pr.len() != header.checked_add(count.checked_mul(2)?)?
            || word(pr, header - 4)? != count
            || word(pr, 40)? != if header == 112 { 3 } else { 4 }
            || word(pr, 44)? != 2
            || (word(pr, 48)?, word(pr, 64)?, word(pr, 80)?) != (9, 10, 11)
        {
            return None;
        }
        let (d, t, p) = (word(pr, 52)?, word(pr, 68)?, word(pr, 84)?);
        if word(pr, 56)? & 0xffff != count * 4 {
            return None;
        }
        let d_words = stream(diffuse, d, count * 4, 4)?;
        let tex = stream(uvs, t, word(pr, 72)? & 0xffff, 8)?;
        let pos = stream(positions, p, word(pr, 88)?, 16)?;
        if header == 128 {
            // The observed normal stream is indexed by the same position
            // slots. This is not verified for lighting in game.
            if word(pr, 96)? != 8 || word(pr, 104)? & 0xffff != pos.len() {
                return None;
            }
            stream(normals?, word(pr, 100)?, pos.len(), 16)?;
            if word(pr, 100)? / 16 != p / 16 {
                return None;
            }
        }
        let mut group = Self {
            corners: Vec::new(),
            indices: Vec::with_capacity(count),
            min: [f32::INFINITY; 3],
            max: [f32::NEG_INFINITY; 3],
        };
        let mut map = HashMap::new();
        for (i, (&pi, &ti)) in pr[header..header + count]
            .iter()
            .zip(&pr[header + count..])
            .enumerate()
        {
            let (pi, ti) = (usize::from(pi), usize::from(ti));
            if pi >= pos.len() / 16 || ti >= tex.len() / 8 {
                return None;
            }
            let corner = Corner {
                position: p + pi * 16,
                uv: t + ti * 8,
                diffuse: word(d_words, i * 4)? as u32,
            };
            let index = if let Some(&known) = map.get(&corner) {
                known
            } else {
                for axis in 0..3 {
                    let coord = f32::from_bits(word(pos, pi * 16 + axis * 4)? as u32);
                    if !coord.is_finite() {
                        return None;
                    }
                    group.min[axis] = group.min[axis].min(coord);
                    group.max[axis] = group.max[axis].max(coord);
                }
                for axis in 0..2 {
                    if !f32::from_bits(word(tex, ti * 8 + axis * 4)? as u32).is_finite() {
                        return None;
                    }
                }
                let index = u16::try_from(group.corners.len()).ok()?;
                group.corners.push(corner);
                map.insert(corner, index);
                index
            };
            group.indices.push(index);
        }
        Some(group)
    }
}

/// A position span is only a lookup key within one verified package view.
/// Shared slices are ambiguous; never select a group by enumeration order.
#[derive(Debug)]
pub struct GroupLookup(Vec<(usize, usize, usize)>);

impl GroupLookup {
    pub fn new(mut groups: Vec<(usize, usize, usize)>) -> Self {
        groups.sort_unstable();
        Self(groups)
    }

    pub fn unique(&self, byte_offset: usize, vertex_count: usize) -> Option<usize> {
        let bytes = vertex_count.checked_mul(16)?;
        if bytes == 0 {
            return None;
        }
        let key = (byte_offset, bytes);
        let at = self
            .0
            .partition_point(|&(start, len, _)| (start, len) < key);
        let &(start, len, group) = self.0.get(at)?;
        if (start, len) != key || self.0.get(at + 1).is_some_and(|&(s, l, _)| (s, l) == key) {
            return None;
        }
        Some(group)
    }
}

/// Asset-local primitive identity. Offsets are relative to the original
/// package, never runtime pointers or a camera identity.
#[derive(Debug)]
pub struct PackageGroup {
    pub article: usize,
    pub primitive_offset: usize,
    pub position_start: usize,
    pub uv_start: usize,
    pub geometry: IndexedGroup,
}

#[derive(Debug)]
pub struct PackageGroups {
    groups: Vec<PackageGroup>,
    lookup: GroupLookup,
    draw_lookup: Vec<(usize, usize, usize)>,
}

#[derive(Clone, Copy)]
struct Part<'a> {
    tag: &'a [u8],
    offset: usize,
    bytes: &'a [u8],
    count: usize,
}

impl PackageGroups {
    /// Build once per package. Refuse ambiguous layouts instead of guessing
    /// ownership. Never use a package match by itself to replace a live draw.
    pub fn parse(file: &[u8]) -> Option<Self> {
        use crate::track_geometry::{StreamKind, TrackGeometryIndex};
        let geometry = TrackGeometryIndex::parse(file)?;
        // Upper bounds keep an unknown package from exhausting the x86 game.
        const MAX_GROUPS: usize = 65_536;
        const MAX_CORNERS: usize = 8_000_000;
        let mut total: usize = 0;
        let mut groups = Vec::new();
        let mut keys = Vec::new();
        let mut draw_keys = Vec::new();
        let n = word(file, 4)? >> 5;
        let mut tables_end = 16 + (n + word(file, 8)?) * 16;
        for article in 0..n {
            let at = 16 + article * 16;
            let root = file.get(at..at + 16)?;
            let start = at.checked_add(word(root, 12)?.checked_mul(16)?)?;
            let end = start.checked_add(word(root, 8)?.checked_mul(16)?)?;
            tables_end = tables_end.max(end);
        }
        let mut regions = Vec::new();
        for article in 0..n {
            let at = 16 + article * 16;
            let root = file.get(at..at + 16)?;
            let start = at.checked_add(word(root, 12)?.checked_mul(16)?)?;
            let end = start.checked_add(word(root, 8)?.checked_mul(16)?)?;
            let mut found = Vec::new();
            for entry in (start..end).step_by(16) {
                let tag = file.get(entry..entry + 4)?;
                if ![b"TV", b"VU", b"FD", b"MN", b"RP"]
                    .iter()
                    .any(|kind| tag[2..].eq_ignore_ascii_case(*kind))
                {
                    continue;
                }
                let attr = word(file, entry + 4)?;
                if attr & 0xff != 3 {
                    return None;
                }
                let offset = entry.checked_add(word(file, entry + 12)?)?;
                let end = offset.checked_add(attr >> 8)?;
                let bytes = file.get(offset..end)?;
                if offset < tables_end || !offset.is_multiple_of(16) || bytes.is_empty() {
                    return None;
                }
                regions.push((offset, end));
                found.push(Part {
                    tag,
                    offset,
                    bytes,
                    count: word(file, entry + 8)?,
                });
            }
            if !found.iter().any(|p| p.tag[2..].eq_ignore_ascii_case(b"RP")) {
                continue;
            }
            let find = |name: &[u8]| {
                let mut matching = found.iter().filter(|p| p.tag.eq_ignore_ascii_case(name));
                let p = matching.next().copied();
                if matching.next().is_some() { None } else { p }
            };
            let pos = find(b"\0\0TV")?;
            let uv = find(b"\0\0VU")?;
            let diff = find(b"\0\0FD")?;
            let norm = find(b"\0\0MN").map(|p| p.bytes);
            for pr in found
                .iter()
                .filter(|p| p.tag[2..].eq_ignore_ascii_case(b"RP"))
            {
                total = total.checked_add(pr.count)?;
                if total > MAX_CORNERS || groups.len() >= MAX_GROUPS {
                    return None;
                }
                let g =
                    IndexedGroup::parse(pr.bytes, pr.count, pos.bytes, uv.bytes, diff.bytes, norm)?;
                let offset = pos.offset.checked_add(word(pr.bytes, 84)?)?;
                let len = word(pr.bytes, 88)?;
                if geometry
                    .locate(0, offset, len, StreamKind::Position)?
                    .article
                    != article
                    || geometry
                        .locate(
                            0,
                            uv.offset.checked_add(word(pr.bytes, 68)?)?,
                            word(pr.bytes, 72)? & 0xffff,
                            StreamKind::Uv,
                        )?
                        .article
                        != article
                {
                    return None;
                }
                keys.push((offset, len, groups.len()));
                draw_keys.push((
                    diff.offset.checked_add(word(pr.bytes, 52)?)?,
                    uv.offset.checked_add(word(pr.bytes, 68)?)?,
                    groups.len(),
                ));
                groups.push(PackageGroup {
                    article,
                    primitive_offset: pr.offset,
                    position_start: pos.offset,
                    uv_start: uv.offset,
                    geometry: g,
                });
            }
        }
        regions.sort_unstable();
        if groups.is_empty() || regions.windows(2).any(|p| p[0].1 > p[1].0) {
            return None;
        }
        draw_keys.sort_unstable();
        Some(Self {
            groups,
            lookup: GroupLookup::new(keys),
            draw_lookup: draw_keys,
        })
    }

    /// Exact DF and UV starts in one already verified package. An optional
    /// further guard rejects draws with a changed number of corners, but an
    /// equal count alone never proves equal order or unchanged clipping.
    pub fn unique_draw(
        &self,
        diffuse: usize,
        uv: usize,
        corners: Option<usize>,
    ) -> Option<&PackageGroup> {
        let key = (diffuse, uv);
        let at = self.draw_lookup.partition_point(|&(d, u, _)| (d, u) < key);
        let &(d, u, index) = self.draw_lookup.get(at)?;
        if (d, u) != key
            || self
                .draw_lookup
                .get(at + 1)
                .is_some_and(|&(d, u, _)| (d, u) == key)
        {
            return None;
        }
        let group = self.groups.get(index)?;
        corners
            .is_none_or(|n| n == group.geometry.indices.len())
            .then_some(group)
    }

    /// Iterate only unambiguous draw keys, in lookup order. Duplicate
    /// keys are rejected even if only one variant would be supported.
    pub(crate) fn draw_sources(&self) -> impl Iterator<Item = ([usize; 2], &PackageGroup)> {
        self.draw_lookup
            .chunk_by(|a, b| (a.0, a.1) == (b.0, b.1))
            .filter_map(|run| match run {
                &[(d, u, i)] => Some(([d, u], self.groups.get(i)?)),
                _ => None,
            })
    }

    pub fn groups(&self) -> &[PackageGroup] {
        &self.groups
    }

    /// Require exactly the whole requested position slice in this package.
    pub fn unique(&self, byte_offset: usize, vertex_count: usize) -> Option<&PackageGroup> {
        self.groups
            .get(self.lookup.unique(byte_offset, vertex_count)?)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    fn set(b: &mut [u8], at: usize, x: u32) {
        b[at..at + 4].copy_from_slice(&x.to_le_bytes());
    }
    fn fixture() -> (Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut pr = vec![0; 112 + 12];
        pr[..4].copy_from_slice(&[3, 0, 2, 2]);
        for (a, v) in [
            (40, 3),
            (44, 2),
            (48, 9),
            (56, 24),
            (64, 10),
            (72, 32),
            (80, 11),
            (88, 48),
            (108, 6),
        ] {
            set(&mut pr, a, v);
        }
        pr[112..].copy_from_slice(&[0, 1, 2, 0, 2, 1, 0, 1, 2, 3, 2, 1]);
        let mut pos = vec![0; 48];
        set(&mut pos, 16, 2.0_f32.to_bits());
        set(&mut pos, 36, (-3.0_f32).to_bits());
        (pr, pos, vec![0; 32], vec![255; 24])
    }

    #[test]
    fn keeps_both_windings_and_distinct_uv_and_color() {
        let (pr, p, t, mut d) = fixture();
        set(&mut d, 20, 0xff00ff00);
        let g = IndexedGroup::parse(&pr, 6, &p, &t, &d, None).unwrap();
        assert_eq!(g.indices, [0, 1, 2, 3, 2, 4]);
        assert_eq!(g.corners[0].position, g.corners[3].position);
        assert_ne!(g.corners[0].uv, g.corners[3].uv);
        assert_ne!(g.corners[1].diffuse, g.corners[4].diffuse);
        assert_eq!(g.min, [0.0, -3.0, 0.0]);
        assert_eq!(g.max, [2.0, 0.0, 0.0]);
    }

    #[test]
    fn rejects_foreign_or_truncated_records() {
        let (mut pr, mut p, t, d) = fixture();
        assert!(IndexedGroup::parse(&pr, 6, &p[..47], &t, &d, None).is_none());
        assert!(IndexedGroup::parse(&pr, usize::MAX, &p, &t, &d, None).is_none());
        pr[112] = 3;
        assert!(IndexedGroup::parse(&pr, 6, &p, &t, &d, None).is_none());
        pr[112] = 0;
        set(&mut p, 0, f32::NAN.to_bits());
        assert!(IndexedGroup::parse(&pr, 6, &p, &t, &d, None).is_none());
    }

    #[test]
    fn exact_group_lookup_refuses_partial_or_ambiguous_spans() {
        let first = GroupLookup::new(vec![(64, 32, 7), (0, 64, 2), (64, 32, 8), (0, 32, 3)]);
        let second = GroupLookup::new(vec![(64, 32, 1)]);
        assert_eq!(first.unique(0, 4), Some(2));
        assert_eq!(first.unique(0, 2), Some(3));
        assert_eq!(first.unique(64, 2), None);
        assert_eq!(first.unique(16, 3), None);
        assert_eq!(first.unique(64, 0), None);
        assert_eq!(first.unique(64, usize::MAX), None);
        assert_eq!(second.unique(64, 2), Some(1));
    }

    #[test]
    #[ignore = "requires an independently captured local track CRP"]
    fn inspect_reference_groups() {
        let path = std::env::var_os("NFS5_REFERENCE_CRP").expect("NFS5_REFERENCE_CRP");
        let file = std::fs::read(path).unwrap();
        let package = PackageGroups::parse(&file).unwrap();
        assert_eq!(package.groups().len(), 19_823);
        let geometry = crate::track_geometry::TrackGeometryIndex::parse(&file).unwrap();
        let mut groups = 0;
        let mut src = 0;
        let mut indexed = 0;
        let mut rejected = 0;
        for article in 0..word(&file, 4).unwrap() >> 5 {
            let at = 16 + article * 16;
            let root = &file[at..at + 16];
            let start = at + word(root, 12).unwrap() * 16;
            let end = start + word(root, 8).unwrap() * 16;
            let mut parts = Vec::new();
            for entry in (start..end).step_by(16) {
                let tag = &file[entry..entry + 4];
                let offset = entry + word(&file, entry + 12).unwrap();
                let len = word(&file, entry + 4).unwrap() >> 8;
                let count = word(&file, entry + 8).unwrap();
                parts.push((tag, offset, &file[offset..offset + len], count));
            }
            if !parts.iter().any(|p| p.0[2..].eq_ignore_ascii_case(b"RP")) {
                continue;
            }
            let part = |name: &[u8]| {
                parts
                    .iter()
                    .find(|p| p.0.eq_ignore_ascii_case(name))
                    .copied()
            };
            let (_, po, positions, _) = part(b"\0\0TV").unwrap();
            let (_, to, uvs, _) = part(b"\0\0VU").unwrap();
            let (_, _, df, _) = part(b"\0\0FD").unwrap();
            let normals = part(b"\0\0MN").map(|p| p.2);
            for (tag, _, bytes, count) in parts {
                if !tag[2..].eq_ignore_ascii_case(b"RP") {
                    continue;
                }
                let Some(g) = IndexedGroup::parse(bytes, count, positions, uvs, df, normals) else {
                    if rejected < 5 {
                        eprintln!("Rejected reference group: article={article} tag={tag:?}");
                    }
                    rejected += 1;
                    continue;
                };
                for (i, &local) in g.indices.iter().enumerate() {
                    let k = g.corners[usize::from(local)];
                    use crate::track_geometry::StreamKind;
                    if i == 0 {
                        assert_eq!(
                            geometry
                                .locate(0, po + k.position, 16, StreamKind::Position)
                                .unwrap()
                                .article,
                            article
                        );
                        assert_eq!(
                            geometry
                                .locate(0, to + k.uv, 8, StreamKind::Uv)
                                .unwrap()
                                .article,
                            article
                        );
                    }
                    let data = bytes.len() - 2 * count;
                    assert_eq!(
                        k.position,
                        word(bytes, 84).unwrap() + usize::from(bytes[data + i]) * 16
                    );
                    assert_eq!(
                        k.uv,
                        word(bytes, 68).unwrap() + usize::from(bytes[data + count + i]) * 8
                    );
                    assert_eq!(
                        k.diffuse,
                        word(df, word(bytes, 52).unwrap() + i * 4).unwrap() as u32
                    );
                }
                groups += 1;
                src += count;
                indexed += g.corners.len();
            }
        }
        eprintln!(
            "reference geometry: groups={groups} rejected={rejected}, corners={src}, indexed={indexed}"
        );
        assert_eq!(
            (groups, rejected, src, indexed),
            (19_823, 0, 4_033_485, 877_417)
        );
    }

    pub(crate) fn fixture_package() -> Vec<u8> {
        let (pr, positions, uvs, diffuse) = fixture();
        let mut file = vec![0; 320];
        file[..4].copy_from_slice(b"karT");
        set(&mut file, 4, (1 << 5) | 26);
        set(&mut file, 12, 1);
        file[16..20].copy_from_slice(b"itrA");
        set(&mut file, 20, 26);
        set(&mut file, 24, 4);
        set(&mut file, 28, 1);
        for (i, (tag, offset, count, bytes)) in [
            (b"\0\0TV", 96, 3, positions),
            (b"\0\0VU", 144, 4, uvs),
            (b"\0\0FD", 176, 6, diffuse),
            (b"\0\0RP", 208, 6, pr),
        ]
        .into_iter()
        .enumerate()
        {
            if offset + bytes.len() > file.len() {
                file.resize(offset + bytes.len(), 0);
            }
            let at = 32 + 16 * i;
            file[at..at + 4].copy_from_slice(tag);
            set(&mut file, at + 4, (bytes.len() as u32) << 8 | 3);
            set(&mut file, at + 8, count);
            set(&mut file, at + 12, (offset - at) as u32);
            file[offset..offset + bytes.len()].copy_from_slice(&bytes);
        }
        file
    }

    #[test]
    fn resident_source_index_does_not_choose_between_duplicate_keys() {
        let mut package = PackageGroups::parse(&fixture_package()).unwrap();
        assert_eq!(package.draw_sources().count(), 1);
        package.draw_lookup.push(package.draw_lookup[0]);
        assert_eq!(package.draw_sources().count(), 0);
        assert!(package.unique_draw(176, 144, Some(6)).is_none());
    }

    #[test]
    fn package_lookup_requires_exact_non_overlapping_assets() {
        let mut file = fixture_package();
        let first = PackageGroups::parse(&file).unwrap();
        let g = first.unique(96, 3).unwrap();
        assert_eq!(g.primitive_offset, 208);
        assert!(core::ptr::eq(
            g,
            first.unique_draw(176, 144, Some(6)).unwrap()
        ));
        assert!(first.unique_draw(176, 144, Some(3)).is_none());
        assert!(first.unique_draw(176, 152, None).is_none());
        assert!(first.unique_draw(180, 144, None).is_none());
        assert!(first.unique(96, 2).is_none());
        assert_eq!(g.geometry.max, [2.0, 0.0, 0.0]);
        set(&mut file, 96 + 16, 5.0_f32.to_bits());
        let second = PackageGroups::parse(&file).unwrap();
        assert_eq!(second.unique(96, 3).unwrap().geometry.max, [5.0, 0.0, 0.0]);
        assert_eq!(g.geometry.max, [2.0, 0.0, 0.0]);
        set(&mut file, 64 + 12, 144 - 64); // diffuse aliases UV stream
        assert!(PackageGroups::parse(&file).is_none());
    }
}

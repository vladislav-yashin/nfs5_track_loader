//! File-relative geometry spans for the observed track CRP layout.
//!
//! A span is a necessary ownership check, not a render decision. Its caller
//! must independently identify the live mapping and the active render pass.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamKind {
    Position,
    Uv,
}

impl StreamKind {
    const fn stride(self) -> usize {
        match self {
            Self::Position => 16,
            Self::Uv => 8,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GeometrySpan {
    pub article: usize,
    pub kind: StreamKind,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug)]
pub struct TrackGeometryIndex {
    file_len: usize,
    spans: Vec<GeometrySpan>,
}

const ENTRY: usize = 16;

fn word(entry: &[u8], at: usize) -> usize {
    u32::from_le_bytes(entry[at..at + 4].try_into().expect("checked CRP entry")) as usize
}

fn table_end(start: usize, count: usize) -> Option<usize> {
    start.checked_add(count.checked_mul(ENTRY)?)
}

impl TrackGeometryIndex {
    /// Recognize the observed little-endian track/article layout only.
    /// Unsupported or inconsistent inputs have no usable geometry index.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let header = bytes.get(..ENTRY)?;
        if &header[..4] != b"karT" || word(header, 4) & 31 != 26 || word(header, 12) != 1 {
            return None;
        }
        let articles = word(header, 4) >> 5;
        let root_end = table_end(ENTRY, articles.checked_add(word(header, 8))?)?;
        if root_end > bytes.len() || articles == 0 {
            return None;
        }
        let mut spans = Vec::new();
        // Track the end of the last part table. This layout emits them in order.
        let mut tables_end = root_end;
        for article in 0..articles {
            let at = table_end(ENTRY, article)?;
            let root = bytes.get(at..at + ENTRY)?;
            if &root[..4] != b"itrA" || word(root, 4) != 26 {
                return None;
            }
            let start = table_end(at, word(root, 12))?;
            let end = table_end(start, word(root, 8))?;
            if start < tables_end || end > bytes.len() {
                return None;
            }
            tables_end = end;
            for part in (start..end).step_by(ENTRY) {
                let entry = &bytes[part..part + ENTRY];
                let kind = if entry[2..4].eq_ignore_ascii_case(b"tv") {
                    StreamKind::Position
                } else if entry[2..4].eq_ignore_ascii_case(b"vu") {
                    StreamKind::Uv
                } else {
                    continue;
                };
                let attr = word(entry, 4);
                let len = attr >> 8;
                if attr & 255 != 3 || len != word(entry, 8).checked_mul(kind.stride())? {
                    return None;
                }
                let start = part.checked_add(word(entry, 12))?;
                let end = start.checked_add(len)?;
                if !start.is_multiple_of(ENTRY) || end > bytes.len() {
                    return None;
                }
                if len != 0 {
                    spans.push(GeometrySpan {
                        article,
                        kind,
                        start,
                        end,
                    });
                }
            }
        }
        spans.sort_unstable_by_key(|s| s.start);
        if spans.first()?.start < tables_end || spans.windows(2).any(|p| p[0].end > p[1].start) {
            return None;
        }
        Some(Self {
            file_len: bytes.len(),
            spans,
        })
    }

    pub fn spans(&self) -> &[GeometrySpan] {
        &self.spans
    }

    /// Check an entire vertex-record interval against one stream within a
    /// mapping already proven to be this specific track file.
    pub fn locate(
        &self,
        file_base: usize,
        address: usize,
        len: usize,
        kind: StreamKind,
    ) -> Option<GeometrySpan> {
        let stride = kind.stride();
        if len == 0 || !len.is_multiple_of(stride) {
            return None;
        }
        file_base.checked_add(self.file_len)?;
        let offset = address.checked_sub(file_base)?;
        let end = offset.checked_add(len)?;
        let i = self.spans.partition_point(|s| s.start <= offset);
        let s = *self.spans.get(i.checked_sub(1)?)?;
        (s.kind == kind && end <= s.end && (offset - s.start).is_multiple_of(stride)).then_some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn write_word(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn fixture() -> Vec<u8> {
        let mut b = vec![0; 160];
        b[..4].copy_from_slice(b"karT");
        write_word(&mut b, 4, (1 << 5) | 26);
        write_word(&mut b, 12, 1);
        b[16..20].copy_from_slice(b"itrA");
        write_word(&mut b, 20, 26);
        write_word(&mut b, 24, 2);
        write_word(&mut b, 28, 1);
        b[34..36].copy_from_slice(b"tv");
        write_word(&mut b, 36, (48 << 8) | 3);
        write_word(&mut b, 40, 3);
        write_word(&mut b, 44, 32);
        b[50..52].copy_from_slice(b"vu");
        write_word(&mut b, 52, (24 << 8) | 3);
        write_word(&mut b, 56, 3);
        write_word(&mut b, 60, 64);
        b
    }

    #[test]
    fn locates_start_and_interior_with_correct_stream_and_stride() {
        let index = TrackGeometryIndex::parse(&fixture()).unwrap();
        assert_eq!(index.spans().len(), 2);
        assert_eq!(
            index.locate(0x1000, 0x1040, 48, StreamKind::Position),
            Some(index.spans()[0])
        );
        assert_eq!(
            index.locate(0x1000, 0x1050, 32, StreamKind::Position),
            Some(index.spans()[0])
        );
        assert_eq!(
            index.locate(0x1000, 0x1078, 8, StreamKind::Uv),
            Some(index.spans()[1])
        );
    }

    #[test]
    fn rejects_wrong_stream_cross_boundary_or_unaligned_inputs() {
        let index = TrackGeometryIndex::parse(&fixture()).unwrap();
        for (addr, len, kind) in [
            (0x1048, 16, StreamKind::Position),
            (0x1060, 32, StreamKind::Position),
            (0x1060, 8, StreamKind::Uv),
            (0x1070, 16, StreamKind::Position),
            (0x1040, 0, StreamKind::Position),
            (0x1100, 16, StreamKind::Position),
            (0x0ff0, 16, StreamKind::Position),
        ] {
            assert!(index.locate(0x1000, addr, len, kind).is_none());
        }
        assert!(
            index
                .locate(usize::MAX - 63, usize::MAX, 16, StreamKind::Position)
                .is_none()
        );
    }

    #[test]
    fn rejects_truncated_tables_aliasing_ranges_and_unknown_header() {
        let b = fixture();
        for n in [0, 15, 47, 127] {
            assert!(TrackGeometryIndex::parse(&b[..n]).is_none());
        }
        let mut overlapping = b.clone();
        write_word(&mut overlapping, 60, 32);
        assert!(TrackGeometryIndex::parse(&overlapping).is_none());
        let mut impossible_count = b.clone();
        write_word(&mut impossible_count, 56, u32::MAX);
        assert!(TrackGeometryIndex::parse(&impossible_count).is_none());
        let mut aliased_table = b.clone();
        write_word(&mut aliased_table, 28, 0);
        assert!(TrackGeometryIndex::parse(&aliased_table).is_none());
        let mut unknown = b;
        unknown[0] = 0;
        assert!(TrackGeometryIndex::parse(&unknown).is_none());
    }
}

//! Builds a game-compatible view of a package's HD BGRA texture archive.
//! The GPU backend reads the original file through the package selection API.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

const HEADER_LEN: usize = 16;
const MAX_FILE: u64 = 1024 * 1024 * 1024;
const BASE_LIMIT: usize = 64;
const NATIVE_LIMIT: usize = 256;
const LARGE_ARCHIVE: u64 = 64 * 1024 * 1024;
// The game loads this alongside cars and other assets in a shared texture
// pool. Leave space for those allocations and for per-texture overhead.
const NATIVE_FILE_BUDGET: u64 = 10 * 1024 * 1024;

struct Entry {
    key: [u8; 4],
    offset: u64,
    end: u64,
    header: [u8; HEADER_LEN],
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn read_at(input: &mut (impl Read + Seek), at: u64, buf: &mut [u8]) -> io::Result<()> {
    input.seek(SeekFrom::Start(at))?;
    input.read_exact(buf)
}

fn u16_at(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

struct Archive {
    header: [u8; HEADER_LEN],
    length: u64,
    entries: Vec<Entry>,
}

impl Archive {
    fn read(input: &mut (impl Read + Seek)) -> io::Result<Option<Self>> {
        let length = input.seek(SeekFrom::End(0))?;
        if length < HEADER_LEN as u64 {
            return Ok(None);
        }
        let mut header = [0; HEADER_LEN];
        read_at(input, 0, &mut header)?;
        if &header[..4] != b"SHPI" {
            return Ok(None);
        }
        let count = u32_at(&header, 8) as usize;
        if length > MAX_FILE
            || u64::from(u32_at(&header, 4)) != length
            || count == 0
            || count > 8192
            || (HEADER_LEN + 8 * count) as u64 > length
        {
            return Err(invalid("invalid SHPI directory"));
        }
        let mut table = vec![0; 8 * count];
        input.read_exact(&mut table)?;
        let mut entries = Vec::with_capacity(count);
        for item in table.as_chunks::<8>().0 {
            let offset = u64::from(u32_at(item, 4));
            if offset < (HEADER_LEN + table.len()) as u64 || offset > length - HEADER_LEN as u64 {
                return Err(invalid("FSH tile offset is outside the archive"));
            }
            entries.push(Entry {
                key: item[..4].try_into().unwrap(),
                offset,
                end: length,
                header: [0; HEADER_LEN],
            });
        }
        let mut storage_order: Vec<_> = (0..count).collect();
        storage_order.sort_unstable_by_key(|&index| entries[index].offset);
        for pair in storage_order.windows(2) {
            entries[pair[0]].end = entries[pair[1]].offset;
        }
        for entry in &mut entries {
            if entry.end - entry.offset < HEADER_LEN as u64 {
                return Err(invalid("overlapping FSH tiles"));
            }
            read_at(input, entry.offset, &mut entry.header)?;
        }
        Ok(Some(Self {
            header,
            length,
            entries,
        }))
    }

    fn needs_native_view(&self) -> bool {
        self.length > LARGE_ARCHIVE
            || self.entries.iter().any(|entry| {
                let (width, height) = entry.dimensions();
                entry.header[0] == 0x7d
                    && (width != height || !width.is_power_of_two() || width > NATIVE_LIMIT)
            })
    }

    fn write_native(
        &self,
        input: &mut (impl Read + Seek),
        output: &mut (impl Write + Seek),
    ) -> io::Result<()> {
        let tile_limit = (0..=BASE_LIMIT.ilog2())
            .map(|shift| BASE_LIMIT >> shift)
            .find(|&side| {
                (HEADER_LEN + self.entries.len() * 8) as u64
                    + self
                        .entries
                        .iter()
                        .map(|entry| 15 + entry.native_len(side))
                        .sum::<u64>()
                    <= NATIVE_FILE_BUDGET
            })
            .ok_or_else(|| invalid("native texture view is too large"))?;
        output.write_all(&self.header)?;
        output.write_all(&vec![0; self.entries.len() * 8])?;
        let mut table = Vec::with_capacity(self.entries.len() * 8);
        for entry in &self.entries {
            let offset = output.stream_position()?;
            let pad = (16 - (offset % 16)) % 16;
            output.write_all(&[0_u8; 16][..pad as usize])?;
            let offset = output.stream_position()?;
            if offset >= NATIVE_FILE_BUDGET {
                return Err(invalid("native texture view is too large"));
            }
            table.extend_from_slice(&entry.key);
            table.extend_from_slice(&(offset as u32).to_le_bytes());
            entry.write_native(input, output, tile_limit)?;
        }
        let size = output.stream_position()?;
        if size > NATIVE_FILE_BUDGET {
            return Err(invalid("native texture view is too large"));
        }
        output.seek(SeekFrom::Start(4))?;
        output.write_all(&(size as u32).to_le_bytes())?;
        output.seek(SeekFrom::Start(HEADER_LEN as u64))?;
        output.write_all(&table)?;
        output.seek(SeekFrom::Start(0))?;
        Ok(())
    }
}

impl Entry {
    fn dimensions(&self) -> (usize, usize) {
        (u16_at(&self.header, 4), u16_at(&self.header, 6))
    }

    fn needs_resize(&self, limit: usize) -> bool {
        let (width, height) = self.dimensions();
        self.header[0] == 0x7d && (width != height || !width.is_power_of_two() || width > limit)
    }

    fn native_side(&self, limit: usize) -> usize {
        let (width, height) = self.dimensions();
        width.max(height).next_power_of_two().min(limit)
    }

    fn native_len(&self, limit: usize) -> u64 {
        if !self.needs_resize(limit) {
            return self.end - self.offset;
        }
        let side = self.native_side(limit);
        // All square BGRA mip levels from side×side down to 1×1.
        HEADER_LEN as u64 + (4 * (4 * side * side - 1) / 3) as u64
    }

    fn write_native(
        &self,
        input: &mut (impl Read + Seek),
        output: &mut impl Write,
        limit: usize,
    ) -> io::Result<()> {
        let (width, height) = self.dimensions();
        let size = self.end - self.offset;
        if !self.needs_resize(limit) {
            if size > NATIVE_FILE_BUDGET {
                return Err(invalid("FSH tile exceeds the native texture budget"));
            }
            input.seek(SeekFrom::Start(self.offset))?;
            if io::copy(&mut input.take(size), output)? != size {
                return Err(invalid("truncated FSH tile"));
            }
            return Ok(());
        }
        if u32_at(&self.header, 0) != 0x7d || width == 0 || height == 0 || width.max(height) > 4096
        {
            return Err(invalid("unsupported HD BGRA tile"));
        }
        let mip_flags = u16_at(&self.header, 14);
        let source_levels = 1 + (mip_flags >> 12);
        if source_levels > width.max(height).ilog2() as usize + 1 {
            return Err(invalid("invalid HD mip count"));
        }
        // Use the nearest existing mip at or above the native texture size.
        // Stretching the original into a square keeps normalized UVs aligned.
        let side = self.native_side(limit);
        let output_levels = side.ilog2() as usize + 1;
        let first = ((width.max(height) / side).max(1).ilog2() as usize).min(source_levels - 1);
        let mut mip_at = self.offset + HEADER_LEN as u64;
        let mut source_mips = Vec::with_capacity(source_levels);
        for level in 0..source_levels {
            let w = (width >> level).max(1);
            let h = (height >> level).max(1);
            let bytes = 4 * w * h;
            source_mips.push((mip_at, w, h, bytes));
            mip_at += bytes as u64;
        }
        if mip_at > self.end {
            return Err(invalid("FSH mip chain extends past its tile"));
        }
        let mut header = self.header;
        header[4..6].copy_from_slice(&(side as u16).to_le_bytes());
        header[6..8].copy_from_slice(&(side as u16).to_le_bytes());
        let flags = (mip_flags & 0x0fff) | ((output_levels - 1) << 12);
        header[14..16].copy_from_slice(&(flags as u16).to_le_bytes());
        output.write_all(&header)?;
        let mut texture = Vec::new();
        let mut tile = Vec::new();
        let mut loaded = usize::MAX;
        for level in 0..output_levels {
            let index = (first + level).min(source_levels - 1);
            let (at, w, h, bytes) = source_mips[index];
            if index != loaded {
                texture.resize(bytes, 0);
                read_at(input, at, &mut texture)?;
                loaded = index;
            }
            let n = side >> level;
            tile.resize(4 * n * n, 0);
            for y in 0..n {
                let center_y = ((2 * y + 1) * h) / (2 * n);
                for x in 0..n {
                    let center_x = ((2 * x + 1) * w) / (2 * n);
                    let src = 4 * (center_y * w + center_x);
                    let dst = 4 * (y * n + x);
                    tile[dst..dst + 4].copy_from_slice(&texture[src..src + 4]);
                }
            }
            output.write_all(&tile)?;
        }
        Ok(())
    }
}

/// Opens a temporary native FSH only when the original needs conversion.
/// The returned file is automatically removed when the game closes its handle.
pub(crate) fn native_texture_view(path: &Path) -> io::Result<Option<File>> {
    let mut source = File::open(path)?;
    let Some(archive) = Archive::read(&mut source)? else {
        return Ok(None);
    };
    if !archive.needs_native_view() {
        return Ok(None);
    }
    static NEXT: AtomicU32 = AtomicU32::new(0);
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    let pid = std::process::id();
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("nfs5-textures-{pid}-{serial}.tmp"));
    let mut output = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(path)?;
    archive.write_native(&mut source, &mut output)?;
    Ok(Some(output))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a local HD BGRA archive in NFS5_REFERENCE_HD_FSH"]
    fn hd_archive_has_a_bounded_native_view_with_the_original_names() {
        let path = std::env::var_os("NFS5_REFERENCE_HD_FSH").unwrap();
        let source = Archive::read(&mut File::open(&path).unwrap())
            .unwrap()
            .unwrap();
        assert!(source.needs_native_view());
        let mut view = native_texture_view(Path::new(&path)).unwrap().unwrap();
        assert_eq!(view.stream_position().unwrap(), 0);
        let native = Archive::read(&mut view).unwrap().unwrap();
        assert!(native.length <= NATIVE_FILE_BUDGET);
        assert_eq!(source.entries.len(), native.entries.len());
        for (original, tile) in source.entries.iter().zip(native.entries) {
            assert_eq!(original.key, tile.key);
            let (w, h) = tile.dimensions();
            assert_eq!(w, h);
            assert!(w.is_power_of_two() && w <= NATIVE_LIMIT);
        }
    }
}

//! PE32 export-directory lookup.
//!
//! The accelerated path has to name a module's exports without going through
//! `GetProcAddress`, because the load it wants to resolve for may have been
//! performed by a middleware from its own module. Reading the export directory
//! in the module's memory is the alternative, and this module is the arithmetic
//! of it with every read injected, so it is exercised in a normal test.
//!
//! The one thing the arithmetic must never get wrong: an export directory stores
//! *relative* virtual addresses. Every value read out of it is an offset from the
//! image base, and a resolved export is `base + rva`. An image loaded at a
//! non-zero base - which is every plug-in - makes the difference between
//! `0x736BCC73` and `0x0000CC73`, i.e. between finding the plug-in and matching
//! nothing at all.

/// Number of names an image may export before the directory is treated as
/// damaged.
pub const MAX_EXPORTS: u32 = 65_536;

/// Fields of one export directory, as offsets from its start.
const NUMBER_OF_NAMES: usize = 24;
const ADDRESS_OF_FUNCTIONS: usize = 28;
const ADDRESS_OF_NAMES: usize = 32;
const ADDRESS_OF_NAME_ORDINALS: usize = 36;

/// One image's export directory, resolved through injected reads.
///
/// `read_u32` returns the dword at a virtual address, `read_string` the
/// NUL-terminated string at one, both `None` when the address is not readable.
pub struct Exports<'a> {
    base: usize,
    directory: usize,
    read_u32: &'a dyn Fn(usize) -> Option<u32>,
    read_string: &'a dyn Fn(usize) -> Option<String>,
}

impl<'a> Exports<'a> {
    /// An export directory at `directory` (an RVA) inside the image at `base`.
    #[must_use]
    pub fn new(
        base: usize,
        directory: usize,
        read_u32: &'a dyn Fn(usize) -> Option<u32>,
        read_string: &'a dyn Fn(usize) -> Option<String>,
    ) -> Self {
        Self {
            base,
            directory,
            read_u32,
            read_string,
        }
    }

    /// The virtual address `name` exports to, or `None`.
    ///
    /// The address is `base + rva`: the directory's entries are offsets, and the
    /// caller compares them against pointers the engine stored, which are
    /// absolute.
    #[must_use]
    pub fn address(&self, name: &str) -> Option<u32> {
        let entry = self.base.checked_add(self.directory)?;
        let count = (self.read_u32)(entry.checked_add(NUMBER_OF_NAMES)?)?;
        if count == 0 || count > MAX_EXPORTS {
            return None;
        }
        let functions = (self.read_u32)(entry.checked_add(ADDRESS_OF_FUNCTIONS)?)? as usize;
        let names = (self.read_u32)(entry.checked_add(ADDRESS_OF_NAMES)?)? as usize;
        let ordinals = (self.read_u32)(entry.checked_add(ADDRESS_OF_NAME_ORDINALS)?)? as usize;
        for index in 0..count as usize {
            let name_entry = self.base.checked_add(names)?.checked_add(index * 4)?;
            let name_rva = (self.read_u32)(name_entry)?;
            if name_rva == 0 {
                continue;
            }
            let candidate = (self.read_string)(self.base.checked_add(name_rva as usize)?)?;
            if candidate != name {
                continue;
            }
            // The ordinal table is an array of words. Reading the dword that
            // contains the word keeps every access aligned and inside the array,
            // so the last odd ordinal cannot cross into the next page.
            let pair_index = index & !1;
            let pair_entry = self
                .base
                .checked_add(ordinals)?
                .checked_add(pair_index * 2)?;
            let pair = (self.read_u32)(pair_entry)?;
            let ordinal = if index & 1 == 0 {
                pair & 0xFFFF
            } else {
                pair >> 16
            } as usize;
            let function_entry = self.base.checked_add(functions)?.checked_add(ordinal * 4)?;
            let rva = (self.read_u32)(function_entry)?;
            if rva == 0 {
                return None;
            }
            return Some((self.base as u64 + u64::from(rva)) as u32);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A plug-in loaded where Windows actually puts one, far from zero.
    const BASE: usize = 0x736B_0000;

    /// A synthetic image: `name -> (ordinal, rva)` plus the name strings.
    struct Image {
        image: HashMap<usize, u32>,
        strings: HashMap<usize, String>,
        base: usize,
        directory: usize,
    }

    impl Image {
        fn new(base: usize, exports: &[(&str, u16, u32)]) -> Self {
            let directory = 0x2500;
            let names_table = 0x2600;
            let ordinals_table = 0x2700;
            let functions_table = 0x2800;
            let mut image = HashMap::new();
            let mut strings = HashMap::new();
            // Directory header.
            image.insert(base + directory + 24, exports.len() as u32);
            image.insert(base + directory + 28, functions_table as u32);
            image.insert(base + directory + 32, names_table as u32);
            image.insert(base + directory + 36, ordinals_table as u32);
            for (index, (name, ordinal, rva)) in exports.iter().enumerate() {
                let name_rva = 0x2900 + index * 0x40;
                image.insert(base + names_table + index * 4, name_rva as u32);
                strings.insert(base + name_rva, (*name).to_owned());
                // The ordinal table is an array of words, written through the
                // dwords that contain them.
                let pair_index = index & !1;
                let pair_entry = base + ordinals_table + pair_index * 2;
                let pair = image.entry(pair_entry).or_insert(0);
                if index & 1 == 0 {
                    *pair = (*pair & 0xFFFF_0000) | u32::from(*ordinal);
                } else {
                    *pair = (*pair & 0xFFFF) | (u32::from(*ordinal) << 16);
                }
                image.insert(base + functions_table + usize::from(*ordinal) * 4, *rva);
            }
            Self {
                image,
                strings,
                base,
                directory,
            }
        }

        /// The export lookup over this image.
        fn resolve(&self, name: &str) -> Option<u32> {
            let read_u32 = |address| self.image.get(&address).copied();
            let read_string = |address| self.strings.get(&address).cloned();
            Exports::new(self.base, self.directory, &read_u32, &read_string).address(name)
        }
    }

    #[test]
    fn an_export_is_resolved_to_its_virtual_address_not_its_rva() {
        // The defect the owner's session exposed: the plug-in sits at 0x736B0000
        // and its entries are RVAs, so a returned RVA matches no stored pointer.
        let image = Image::new(
            BASE,
            &[
                ("_THRASH_drawspritemesh@12", 0, 0xCC73),
                ("_THRASH_drawtristrip@12", 1, 0x1A2B4),
            ],
        );
        assert_eq!(
            image.resolve("_THRASH_drawspritemesh@12"),
            Some(0x736B_CC73),
            "the export is an RVA; the answer is base + RVA"
        );
        assert_eq!(
            image.resolve("_THRASH_drawtristrip@12"),
            Some(0x736B_0000 + 0x1A2B4)
        );
    }

    #[test]
    fn the_first_two_names_share_one_ordinal_word() {
        // Two names, ordinals 3 and 4: index 0 reads the low word, index 1 the
        // high word of the same dword.
        let image = Image::new(
            BASE,
            &[("_THRASH_a@0", 3, 0x100), ("_THRASH_b@0", 4, 0x200)],
        );
        assert_eq!(image.resolve("_THRASH_a@0"), Some(0x736B_0100));
        assert_eq!(image.resolve("_THRASH_b@0"), Some(0x736B_0200));
    }

    #[test]
    fn an_unknown_name_and_a_damaged_directory_resolve_to_nothing() {
        let image = Image::new(BASE, &[("_THRASH_a@0", 0, 0x100)]);
        assert_eq!(image.resolve("_THRASH_missing@4"), None);
        // Nothing readable at all.
        let missing = Exports::new(BASE, 0x2500, &|_| None, &|_| None);
        assert_eq!(missing.address("_THRASH_a@0"), None);
        // Absurd name count: treated as damage, not walked.
        let absurd = Exports::new(BASE, 0x2500, &|_| Some(MAX_EXPORTS + 1), &|_| None);
        assert_eq!(absurd.address("_THRASH_a@0"), None);
        // An export whose function entry is empty.
        let empty = Image::new(BASE, &[("_THRASH_zero@0", 0, 0)]);
        assert_eq!(empty.resolve("_THRASH_zero@0"), None);
    }

    #[test]
    fn a_zero_base_hides_the_rva_bug_and_a_real_base_does_not() {
        // Why the earlier tests missed it: with the base at zero the RVA and the
        // VA are the same number. The same image at two bases proves the sum is
        // taken from the base, never from the RVA alone.
        let low = Image::new(0, &[("_THRASH_a@0", 0, 0x1234)]);
        let high = Image::new(BASE, &[("_THRASH_a@0", 0, 0x1234)]);
        assert_eq!(low.resolve("_THRASH_a@0"), Some(0x1234));
        assert_eq!(high.resolve("_THRASH_a@0"), Some(0x736B_1234));
    }
}

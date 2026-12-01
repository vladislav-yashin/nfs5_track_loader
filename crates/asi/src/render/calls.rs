//! Attribution of a submission call to the track geometry pass.
//!
//! World geometry reaches the renderer plug-in from a family of sibling
//! functions, all called from one dispatcher near `0x0053F6C0`. Each stages
//! pre-transformed vertices into the submitting object - count at `+0x10C04`,
//! vertices at `+0x434`, indices at `+0x10034` - and ends with a draw call, so a
//! call's *return address* is enough to tell where it came from: `[esp]` on entry
//! names the caller, and no call site has to be patched.
//!
//! | function | range | draw sites |
//! | --- | --- | --- |
//! | `FUN_00540CE0` | `0x00540CE0..=0x00542320` | `0x005422F5` strip, `0x00542304` mesh |
//! | `FUN_00542330` | `0x00542330..=0x00543ADE` | `0x00543AB3` strip, `0x00543AC2` mesh |
//! | `FUN_00543AE0` | `0x00543AE0..=0x00544A16` | `0x005449FA` mesh |
//! | `FUN_00544A20` | `0x00544A20..=0x00545AC7` | `0x00545AAB` mesh |
//! | `FUN_00545AD0` | `0x00545AD0..=0x00546E4A` | `0x00546E17` mesh |
//! | `FUN_00546E50` | `0x00546E50..=0x005483BD` | `0x00548372` mesh |
//!
//! The last two were added after the first fully armed in-game run absorbed
//! nothing: they are called from the same dispatcher as the first four
//! (`0x0053F72F` and `0x0053F90D`, against `0x0053F6CF`, `0x0053F70F`,
//! `0x0053F937` and `0x0053F961`), they submit through the same
//! `drawtrimesh@12` entry, and they push the same three arguments from the same
//! three staging offsets. A caller list that stops at the fourth function
//! therefore forwards the world untouched.
//!
//! Both variants of the strip sites push the same three arguments before
//! branching - count, vertex array, index array - so `drawtristrip@12` is the
//! indexed strip form, not a count-only call: at `0x005422F5` the engine pushes
//! `[ebx+0x10034]`, `[ebx+0x434]` and `[ebx+0x10C04]` on both paths.
//!
//! One more indirection has to be peeled. `FUN_0057D780(count, vertices, indices)`
//! is a thin forwarder that calls `drawtrimesh@12` through the table - it reads a
//! cached pointer at `0x006ABE10` that nothing in the executable ever writes, so
//! the table path is the one taken - and ten call sites use it. A submission that
//! arrives that way reports `0x0057D79E` as its return address, whoever really
//! asked for the draw, so [`caller`] follows one more frame for it: the forwarder
//! pushes exactly its three arguments, which puts the real caller's return address
//! at `[esp+0x10]` inside the shim.
//!
//! Draw calls from anywhere else - the sprite paths, the front end - carry a return
//! address outside these ranges and are forwarded untouched.

/// The sibling functions that submit geometry through the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caller {
    /// Symbol name used in the log.
    pub name: &'static str,
    pub start: usize,
    pub end: usize,
}

/// The submitters, in address order.
pub const CALLERS: [Caller; 6] = [
    Caller {
        name: "FUN_00540ce0",
        start: 0x0054_0CE0,
        end: 0x0054_2320,
    },
    Caller {
        name: "FUN_00542330",
        start: 0x0054_2330,
        end: 0x0054_3ADE,
    },
    Caller {
        name: "FUN_00543ae0",
        start: 0x0054_3AE0,
        end: 0x0054_4A16,
    },
    Caller {
        name: "FUN_00544a20",
        start: 0x0054_4A20,
        end: 0x0054_5AC7,
    },
    Caller {
        name: "FUN_00545ad0",
        start: 0x0054_5AD0,
        end: 0x0054_6E4A,
    },
    Caller {
        name: "FUN_00546e50",
        start: 0x0054_6E50,
        end: 0x0054_83BD,
    },
];

/// First byte of the forwarder that calls the table on somebody else's behalf.
pub const FORWARDER_START: usize = 0x0057_D780;
/// Last byte of the forwarder.
pub const FORWARDER_END: usize = 0x0057_D7B4;

/// The caller that owns a return address, if any.
///
/// `return_address` is the value `[esp]` held on entry to the shim and `outer` the
/// value one argument block further up, which is where the real caller's return
/// address sits when the draw came through [`FORWARDER_START`].
///
/// The ranges are the ones the disassembler reports for the functions, and a
/// return address of a call at the very end of a function falls inside them, so
/// no slack is needed: the return addresses of the eight direct sites (two strip,
/// six mesh, `site + 6` because `call dword ptr [abs32]` is six bytes) all land
/// inside the range that owns them. The forwarder's internal site at
/// `0x0057D79E` owns nothing by design: it is recognised, and the frame above it
/// is used instead.
#[must_use]
pub fn caller(return_address: usize, outer: usize) -> Option<&'static Caller> {
    let address = if (FORWARDER_START..=FORWARDER_END).contains(&return_address) {
        // The draw was asked for by whoever called the forwarder.
        outer
    } else {
        return_address
    };
    CALLERS
        .iter()
        .find(|caller| (caller.start..=caller.end).contains(&address))
}

/// How the game describes the primitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Topology {
    /// `drawtrimesh@12`: `count` triangles, each three index entries.
    Mesh,
    /// `drawtristrip@12`: a triangle strip of `count + 2` vertices.
    Strip,
}

impl Topology {
    /// Number of vertices the submission refers to.
    #[must_use]
    pub fn vertex_count(self, count: i32) -> usize {
        match self {
            Self::Mesh => count.max(0) as usize * 3,
            Self::Strip => count.max(0) as usize + 2,
        }
    }
}

/// Why a submission cannot be expanded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    /// `count` was zero or negative.
    Empty,
    /// More vertices than the engine can stage in one call.
    TooManyVertices,
    /// The vertex span does not cover the referenced vertices.
    ShortVertices,
    /// The index array does not cover the referenced vertices.
    ShortIndices,
    /// An index points outside the submitted vertex array.
    IndexOutOfRange,
    /// The vertex stride is neither of the two the engine uses.
    UnknownStride,
}

impl Rejection {
    /// Stable wording for the log.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Self::Empty => "the submission is empty",
            Self::TooManyVertices => "the submission exceeds the engine's staging span",
            Self::ShortVertices => "the vertex span is shorter than the submission",
            Self::ShortIndices => "the index array is shorter than the submission",
            Self::IndexOutOfRange => "an index points outside the vertex array",
            Self::UnknownStride => "the vertex stride is neither 40 nor 32 bytes",
        }
    }
}

/// Largest number of vertices the engine stages for one submission: the span
/// between the vertex array at `this+0x434` and the index array at `this+0x10034`
/// is `0xFC00` bytes, which is 1612 vertices of 40 bytes.
pub const MAX_VERTICES: usize = 0xFC00 / 40;

/// Expands a submission into triangle corner indices.
///
/// The vertices themselves are not touched: the caller keeps the staged bytes
/// and copies only the vertices the corners refer to.
///
/// `vertex_bytes` is the span that is actually readable, which is the engine's
/// whole staging area rather than just the vertices one submission needs: an
/// indexed submission addresses the staged array directly, so an index may point
/// past `count * 3` exactly as it does for the plug-in.
pub fn triangles(
    topology: Topology,
    count: i32,
    vertex_bytes: usize,
    stride: usize,
    indices: Option<&[i32]>,
) -> Result<Vec<u32>, Rejection> {
    if count <= 0 {
        return Err(Rejection::Empty);
    }
    if stride != 40 && stride != 32 {
        return Err(Rejection::UnknownStride);
    }
    let referenced = topology.vertex_count(count);
    if referenced > MAX_VERTICES {
        return Err(Rejection::TooManyVertices);
    }
    let span = vertex_bytes / stride;
    if span == 0 {
        return Err(Rejection::ShortVertices);
    }

    let index_of = |position: usize| -> Result<u32, Rejection> {
        match indices {
            Some(indices) => {
                let value = *indices.get(position).ok_or(Rejection::ShortIndices)?;
                if value < 0 {
                    return Err(Rejection::IndexOutOfRange);
                }
                Ok(value as u32)
            }
            None => Ok(position as u32),
        }
    };

    let mut corners = Vec::with_capacity(count as usize * 3);
    match topology {
        Topology::Mesh => {
            for triangle in 0..count as usize {
                for corner in 0..3 {
                    corners.push(index_of(triangle * 3 + corner)?);
                }
            }
        }
        Topology::Strip => {
            for triangle in 0..count as usize {
                corners.push(index_of(triangle)?);
                corners.push(index_of(triangle + 1)?);
                corners.push(index_of(triangle + 2)?);
            }
        }
    }
    if corners
        .iter()
        .max()
        .is_some_and(|highest| *highest as usize >= span)
    {
        return Err(Rejection::IndexOutOfRange);
    }
    Ok(corners)
}

/// The geometry of one accelerated draw.
///
/// The engine stages one submission's vertices into a single span, so a batch is
/// that span's referenced vertices, copied out, plus the expanded index list.
/// Copying the whole referenced span keeps the expanded indices valid without a
/// remap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    /// Copied vertex bytes, `stride` bytes per vertex.
    pub vertices: Vec<u8>,
    pub stride: u32,
    /// Triangle corner indices into `vertices`.
    pub indices: Vec<u32>,
}

impl Batch {
    /// Copies one submission into a drawable batch.
    ///
    /// # Errors
    ///
    /// Returns the reason the submission cannot be drawn; the caller forwards the
    /// call to the plug-in instead.
    pub fn from_submission(
        topology: Topology,
        count: i32,
        vertices: &[u8],
        stride: u32,
        indices: Option<&[i32]>,
    ) -> Result<Self, Rejection> {
        let corners = triangles(topology, count, vertices.len(), stride as usize, indices)?;
        // `triangles` bounded every corner by the readable span, so the highest
        // one names the last vertex the batch needs.
        let needed = corners
            .iter()
            .max()
            .map_or(0, |highest| *highest as usize + 1);
        Ok(Self {
            vertices: vertices[..needed * stride as usize].to_vec(),
            stride,
            indices: corners,
        })
    }

    /// Number of triangles in the batch.
    #[must_use]
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

/// Which texture page the accelerated path takes over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    /// The page handle given in the configuration.
    Handle(u32),
    /// The first page a track submission is drawn with.
    FirstSeen,
}

impl Selection {
    /// Parses the configuration value: `auto` or a decimal handle.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Self::FirstSeen,
            other => other
                .parse::<u32>()
                .map_or(Self::FirstSeen, Selection::Handle),
        }
    }
}

/// Resolves the page the accelerated path takes over, once per session.
#[derive(Debug, Clone)]
pub struct PageChoice {
    selection: Selection,
    chosen: Option<u32>,
}

impl PageChoice {
    /// A choice that has not settled on a page yet.
    #[must_use]
    pub fn new(selection: Selection) -> Self {
        let chosen = match selection {
            Selection::Handle(handle) => Some(handle),
            Selection::FirstSeen => None,
        };
        Self { selection, chosen }
    }

    /// The page that is taken over, once known.
    #[must_use]
    pub fn chosen(&self) -> Option<u32> {
        self.chosen
    }

    /// Reopens the automatic selection, keeping the configured kind.
    ///
    /// The front end binds menu pages long before a race, so a choice carried over
    /// from the menu names a page the race never draws and no submission of that
    /// session is ever absorbed. A session boundary reopens it, and the first
    /// attributed submission of the new session settles it again.
    pub fn reset(&mut self) {
        self.chosen = match self.selection {
            Selection::Handle(handle) => Some(handle),
            Selection::FirstSeen => None,
        };
    }

    /// `true` when geometry drawn with `handle` belongs to the accelerated page.
    ///
    /// The automatic selection settles on the first submission, and only that
    /// submission's page is taken over afterwards, so the accelerated path can
    /// never widen to a second page on its own.
    pub fn absorbs(&mut self, handle: Option<u32>) -> bool {
        let Some(handle) = handle else {
            return false;
        };
        match self.chosen {
            Some(chosen) => chosen == handle,
            None => {
                if self.selection == Selection::FirstSeen {
                    self.chosen = Some(handle);
                    true
                } else {
                    false
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRISTRIP_SITE: usize = 0x0054_22F5;
    const MESH_SITE_2: usize = 0x0054_3AC2;

    /// A direct submission: the shim sees the caller's return address on the top
    /// of the stack, and the frame above it is irrelevant.
    fn direct(site: usize) -> Option<&'static Caller> {
        caller(site + 6, 0)
    }

    #[test]
    fn every_documented_site_attributes_to_its_owner() {
        // The seven sites that call `drawtrimesh@12` / `drawtristrip@12` directly.
        for (site, owner) in [
            (0x0054_22F5, "FUN_00540ce0"),
            (0x0054_2304, "FUN_00540ce0"),
            (0x0054_3AB3, "FUN_00542330"),
            (0x0054_3AC2, "FUN_00542330"),
            (0x0054_49FA, "FUN_00543ae0"),
            (0x0054_5AAB, "FUN_00544a20"),
            (0x0054_6E17, "FUN_00545ad0"),
            (0x0054_8372, "FUN_00546e50"),
        ] {
            let return_address = site + 6;
            let caller = direct(site).unwrap_or_else(|| {
                panic!("{site:#010X} returns to {return_address:#010X}, which owns no caller")
            });
            assert_eq!(caller.name, owner, "site {site:#010X}");
        }
    }

    #[test]
    fn a_submission_through_the_forwarder_is_attributed_to_its_real_caller() {
        // `FUN_0057D780(count, vertices, indices)` calls the table itself, so the
        // shim sees its own site as the return address. One argument block further
        // up is the caller that asked for the draw.
        let through = 0x0057_D798 + 6;
        assert_eq!(
            caller(through, 0),
            None,
            "the forwarder itself owns nothing"
        );
        assert_eq!(
            caller(through, 0x0054_22FB).map(|c| c.name),
            Some("FUN_00540ce0"),
            "the real caller is one frame up"
        );
        assert_eq!(
            caller(through, 0x0054_8378).map(|c| c.name),
            Some("FUN_00546e50")
        );
        // And a frame that owns nothing still owns nothing.
        assert_eq!(caller(through, 0x0040_1234), None);
    }

    #[test]
    fn other_draw_sites_are_not_world_geometry() {
        for site in [0x0046_7D16_usize, 0x0057_2E82, 0x0056_DD70, 0x0054_91FD] {
            assert_eq!(direct(site), None, "site {site:#010X} must not absorb");
        }
        assert_eq!(caller(0, 0), None);
        assert_eq!(
            caller(0x0054_0CDF, 0),
            None,
            "one byte before the first caller"
        );
        assert_eq!(
            caller(0x0054_83BE, 0),
            None,
            "one byte after the last caller"
        );
    }

    #[test]
    fn ranges_do_not_overlap() {
        let mut ordered = CALLERS.to_vec();
        ordered.sort_by_key(|caller| caller.start);
        for pair in ordered.windows(2) {
            assert!(
                pair[0].end < pair[1].start,
                "{} and {} overlap",
                pair[0].name,
                pair[1].name
            );
        }
    }

    fn vertices(triangles: usize) -> usize {
        triangles * 3 * 40
    }

    #[test]
    fn a_mesh_expands_into_its_triangles() {
        let corners = triangles(Topology::Mesh, 2, vertices(2), 40, None).expect("expands");
        assert_eq!(corners, vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn an_indexed_mesh_uses_the_index_array() {
        let indices = [4_i32, 1, 7, 2, 2, 8];
        let corners =
            triangles(Topology::Mesh, 2, vertices(3), 40, Some(&indices)).expect("expands");
        assert_eq!(corners, vec![4, 1, 7, 2, 2, 8]);
    }

    #[test]
    fn a_strip_expands_each_slide_of_three() {
        let corners = triangles(Topology::Strip, 2, vertices(2), 40, None).expect("expands");
        // Three vertices give one triangle; four give two.
        assert_eq!(corners, vec![0, 1, 2, 1, 2, 3]);
    }

    #[test]
    fn an_indexed_strip_follows_the_index_array() {
        let indices = [3_i32, 2, 1, 0];
        let corners =
            triangles(Topology::Strip, 2, vertices(4), 40, Some(&indices)).expect("expands");
        assert_eq!(corners, vec![3, 2, 1, 2, 1, 0]);
    }

    #[test]
    fn the_second_uv_stride_is_accepted_too() {
        let corners = triangles(Topology::Mesh, 1, 32 * 3, 32, None).expect("expands");
        assert_eq!(corners, vec![0, 1, 2]);
    }

    #[test]
    fn every_rejection_has_a_reason() {
        assert_eq!(
            triangles(Topology::Mesh, 0, 0, 40, None),
            Err(Rejection::Empty)
        );
        assert_eq!(
            triangles(Topology::Mesh, 1, 0, 44, None),
            Err(Rejection::UnknownStride)
        );
        assert_eq!(
            triangles(Topology::Mesh, 1, 0, 40, None),
            Err(Rejection::ShortVertices)
        );
        assert_eq!(
            triangles(Topology::Mesh, 1, 119, 40, None),
            Err(Rejection::IndexOutOfRange)
        );
        assert_eq!(
            triangles(Topology::Mesh, 1, 120, 40, Some(&[0])),
            Err(Rejection::ShortIndices)
        );
        assert_eq!(
            triangles(Topology::Mesh, 1, 120, 40, Some(&[0, 1, 3])),
            Err(Rejection::IndexOutOfRange)
        );
        assert_eq!(
            triangles(Topology::Mesh, 1, 120, 40, Some(&[0, -1, 2])),
            Err(Rejection::IndexOutOfRange)
        );
        // 538 vertices per mesh call would be 1614 vertices: past the span.
        assert_eq!(
            triangles(Topology::Mesh, 538, MAX_VERTICES * 40, 40, None),
            Err(Rejection::TooManyVertices)
        );
        for rejection in [
            Rejection::Empty,
            Rejection::TooManyVertices,
            Rejection::ShortVertices,
            Rejection::ShortIndices,
            Rejection::IndexOutOfRange,
            Rejection::UnknownStride,
        ] {
            assert!(!rejection.reason().is_empty());
        }
    }

    #[test]
    fn the_staging_span_holds_1612_vertices() {
        assert_eq!(MAX_VERTICES, 1612);
        // A full mesh submission of 1612 vertices is 537 triangles plus one
        // corner, and 537 triangles verify.
        assert!(triangles(Topology::Mesh, 537, MAX_VERTICES * 40, 40, None).is_ok());
    }

    #[test]
    fn the_automatic_page_settles_on_the_first_submission() {
        let mut choice = PageChoice::new(Selection::FirstSeen);
        assert_eq!(choice.chosen(), None);
        assert!(choice.absorbs(Some(7)));
        assert_eq!(choice.chosen(), Some(7));
        assert!(choice.absorbs(Some(7)));
        assert!(!choice.absorbs(Some(8)), "a second page is forwarded");
        assert!(!choice.absorbs(None));
        assert_eq!(choice.chosen(), Some(7));
    }

    #[test]
    fn a_configured_page_is_taken_over_and_no_other() {
        let mut choice = PageChoice::new(Selection::Handle(9));
        assert_eq!(choice.chosen(), Some(9));
        assert!(choice.absorbs(Some(9)));
        assert!(!choice.absorbs(Some(7)));
        assert!(!choice.absorbs(None));
    }

    #[test]
    fn the_page_selection_parses_the_configuration_value() {
        assert_eq!(Selection::parse("auto"), Selection::FirstSeen);
        assert_eq!(Selection::parse(""), Selection::FirstSeen);
        assert_eq!(Selection::parse(" 42 "), Selection::Handle(42));
        assert_eq!(Selection::parse("not a number"), Selection::FirstSeen);
    }

    #[test]
    fn the_two_sites_the_task_names_are_attributed() {
        assert_eq!(
            caller(TRISTRIP_SITE + 6, 0).map(|c| c.name),
            Some("FUN_00540ce0")
        );
        assert_eq!(
            caller(MESH_SITE_2 + 6, 0).map(|c| c.name),
            Some("FUN_00542330")
        );
    }

    #[test]
    fn a_batch_copies_only_the_referenced_vertices() {
        // Two triangles, but a span with room for ten vertices: the batch stops
        // at the six the submission references.
        let mut bytes = vec![0_u8; 10 * 40];
        for index in 0..10 {
            bytes[index * 40] = index as u8;
        }
        let batch = Batch::from_submission(Topology::Mesh, 2, &bytes, 40, None).expect("batch");
        assert_eq!(batch.vertices.len(), 6 * 40);
        assert_eq!(batch.triangles(), 2);
        assert_eq!(batch.indices, vec![0, 1, 2, 3, 4, 5]);
        // The copied bytes are the referenced prefix, in order.
        assert_eq!(batch.vertices[0], 0);
        assert_eq!(batch.vertices[5 * 40], 5);
    }

    #[test]
    fn a_strip_batch_copies_count_plus_two_vertices() {
        let bytes = vec![0_u8; 6 * 40];
        let batch = Batch::from_submission(Topology::Strip, 3, &bytes, 40, None).expect("batch");
        assert_eq!(batch.triangles(), 3);
        assert_eq!(batch.indices, vec![0, 1, 2, 1, 2, 3, 2, 3, 4]);
        // Three triangles need five vertices, which is the whole span.
        assert_eq!(batch.vertices.len(), 5 * 40);
    }

    #[test]
    fn a_batch_keeps_the_index_array_of_an_indexed_submission() {
        let bytes = vec![0_u8; 5 * 32];
        let indices = [4_i32, 1, 0];
        let batch =
            Batch::from_submission(Topology::Mesh, 1, &bytes, 32, Some(&indices)).expect("batch");
        assert_eq!(batch.stride, 32);
        assert_eq!(batch.indices, vec![4, 1, 0]);
        // Only the vertices the submission refers to are copied: the highest
        // index is 4, so five vertices come along.
        assert_eq!(batch.vertices.len(), 5 * 32);
    }

    #[test]
    fn a_rejected_submission_produces_no_batch() {
        assert_eq!(
            Batch::from_submission(Topology::Mesh, 1, &[], 40, None),
            Err(Rejection::ShortVertices)
        );
    }
}

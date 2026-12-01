//! Per-frame bucketing and flush policy.
//!
//! The engine submits geometry one call at a time, so a frame of track world
//! reaches the plug-in as hundreds of draws. The accelerated path collects
//! consecutive submissions into buckets instead, so the same frame becomes a
//! handful of hardware draws - but it must not change the order in which blended
//! geometry lands in the frame.
//!
//! Two submissions share a bucket when they agree on [`Key`]: the page they are
//! textured from, their [`Class`] and the clip rectangle in force. What they may
//! then do with that bucket depends on the class alone:
//!
//! - a cut-out page is drawn with a cut-out test under the depth test, so its
//!   triangles are order-free: a submission joins *any* open bucket with its key,
//!   and a full bucket may be closed and replaced while an older one of the same
//!   key stays open;
//! - a blended page has to reach the frame in submission order: a submission may
//!   only join the most recent bucket, and only while that bucket is blended with
//!   the same key. A blended bucket closes for good as soon as a different key is
//!   submitted after it ([`Batcher::is_order_free`] states the difference).
//!
//! Two properties of the code the engine submits are not part of [`Key`] but are
//! still needed to concatenate vertex buffers safely. A bucket keeps the vertex
//! stride of the submission that opened it, and a submission whose stride differs
//! opens a bucket of its own rather than mixing layouts in one buffer. And a
//! submission is only stored when its stride spans whole vertices and its index
//! list is a whole number of triangles: either fault is reported as a rejection
//! returned to the caller, which forwards the call to the plug-in untouched.
//!
//! A rejected submission still closes the blended bucket the frame has moved past,
//! so forwarding it can never reorder geometry; with nothing to close, its result
//! is [`Accepted::default`].
// The bucket policy is the contract this module documents: the interception
// drives the batcher and the pipeline draws what it returns, and the whole of it
// stays here so a frame's draw count is checked by tests without a game process.
#![cfg_attr(not(test), allow(dead_code))]

use crate::render::calls::Batch;
use crate::render::page::Class;

/// Vertex count one bucket holds by default: the largest a 16-bit index names.
pub const DEFAULT_VERTEX_CAPACITY: usize = 65_535;

/// Index count one bucket holds by default, three indices a vertex.
pub const DEFAULT_INDEX_CAPACITY: usize = 196_605;

/// What makes two submissions drawable together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    /// The texture page the geometry is drawn with.
    pub page: u32,
    /// How that page has to be drawn, which is what orders the frame.
    pub class: Class,
    /// The clip rectangle in force, in logical screen coordinates.
    pub clip: [i32; 4],
}

/// One draw call's worth of geometry, in submission order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bucket {
    key: Key,
    stride: u32,
    vertices: Vec<u8>,
    indices: Vec<u32>,
    triangles: usize,
}

impl Bucket {
    /// What the absorbed submissions agreed on.
    #[must_use]
    pub fn key(&self) -> Key {
        self.key
    }

    /// Bytes per vertex of the absorbed submissions.
    #[must_use]
    pub fn stride(&self) -> u32 {
        self.stride
    }

    /// The absorbed vertices, in submission order.
    #[must_use]
    pub fn vertices(&self) -> &[u8] {
        &self.vertices
    }

    /// The absorbed triangle corners, indexed into [`Bucket::vertices`].
    #[must_use]
    pub fn indices(&self) -> &[u32] {
        &self.indices
    }

    /// How many triangles the bucket draws.
    #[must_use]
    pub fn triangles(&self) -> usize {
        self.triangles
    }

    /// How many vertices the bucket holds.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.vertices
            .len()
            .checked_div(self.stride as usize)
            .unwrap_or(0)
    }
}

/// Counters for the once-a-second log line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Buckets opened.
    pub buckets: u32,
    /// Buckets returned for drawing, whether closed or flushed.
    pub draws: u32,
    /// Triangles stored in a bucket.
    pub absorbed_triangles: u32,
    /// Triangles forwarded to the plug-in untouched, or lost to a rejection.
    pub forwarded_triangles: u32,
}

/// The result of one [`Batcher::push`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Accepted {
    /// Triangles of this submission that a bucket now holds.
    pub stored_triangles: usize,
    /// Buckets that have to be drawn now, in order.
    pub ready: Vec<Bucket>,
}

/// Buckets one frame's submissions.
#[derive(Debug)]
pub struct Batcher {
    vertex_capacity: usize,
    index_capacity: usize,
    open: Vec<Bucket>,
    stats: Stats,
}

impl Batcher {
    /// A batcher whose buckets never hold more than the given capacity.
    ///
    /// `vertex_capacity` counts vertices and `index_capacity` counts indices, so
    /// a bucket's vertex bytes are divided by its stride before they are
    /// compared. A capacity of zero accepts nothing, which is a configuration to
    /// report rather than to correct here.
    #[must_use]
    pub fn new(vertex_capacity: usize, index_capacity: usize) -> Self {
        Self {
            vertex_capacity,
            index_capacity,
            open: Vec::new(),
            stats: Stats::default(),
        }
    }

    /// Adds one submission to the bucket it belongs to, and returns the buckets
    /// that have to be drawn now, in order.
    ///
    /// A submission is accepted only when its stride spans whole vertices and its
    /// index list is a whole number of triangles; both are reported as a
    /// rejection, not as a panic, and so is a submission that is larger than a
    /// bucket's capacity on its own. A rejected submission stores nothing and is
    /// counted as forwarded, and any bucket this push had to close is still
    /// returned in [`Accepted::ready`], so a forwarded call is never drawn before
    /// blended geometry that arrived earlier.
    pub fn push(&mut self, key: Key, submission: &Batch) -> Accepted {
        let mut ready = Vec::new();
        if self
            .open
            .last()
            .is_some_and(|bucket| bucket.key.class == Class::Blended && bucket.key != key)
        {
            // Everything opened before the bucket that is closing has to be drawn
            // first: a blended bucket is composited onto whatever the frame already
            // holds, so an opaque bucket that arrived earlier must be in it.
            let last = self.open.len().saturating_sub(1);
            ready.extend(self.close_up_to(last));
        }
        if let Some(stored) = self.store(key, submission) {
            ready.extend(stored.closed);
            Accepted {
                stored_triangles: stored.triangles,
                ready,
            }
        } else {
            self.note_forwarded(submission.indices.len() / 3);
            Accepted {
                ready,
                ..Accepted::default()
            }
        }
    }

    /// Closes every open bucket, in order.
    pub fn flush(&mut self) -> Vec<Bucket> {
        let closed = core::mem::take(&mut self.open);
        self.stats.draws = self.stats.draws.saturating_add(count(closed.len()));
        closed
    }

    /// Counts a submission that was forwarded to the plug-in untouched.
    pub fn note_forwarded(&mut self, triangles: usize) {
        self.stats.forwarded_triangles = self
            .stats
            .forwarded_triangles
            .saturating_add(count(triangles));
    }

    /// The counters of this frame so far.
    #[must_use]
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// How many buckets are still open.
    #[must_use]
    pub fn open_buckets(&self) -> usize {
        self.open.len()
    }

    /// Whether the class of a key may be merged with a bucket that is not the
    /// most recent one.
    #[must_use]
    pub fn is_order_free(class: Class) -> bool {
        class == Class::Cutout
    }

    /// Stores one submission, or reports that it has to be forwarded.
    ///
    /// A bucket that closes to make room is reported in the result, because it
    /// has to be drawn before the submission that could not join it.
    fn store(&mut self, key: Key, submission: &Batch) -> Option<Stored> {
        if !drawable(submission) {
            return None;
        }
        let vertices = vertices_of(submission);
        if vertices > self.vertex_capacity || submission.indices.len() > self.index_capacity {
            return None;
        }
        let triangles = submission.triangles();
        self.stats.absorbed_triangles = self
            .stats
            .absorbed_triangles
            .saturating_add(count(triangles));
        match self.target(key, submission) {
            Target::Join(index) => {
                self.absorb(index, submission);
                Some(Stored {
                    triangles,
                    closed: Vec::new(),
                })
            }
            Target::Replace(index) => Some(Stored {
                triangles,
                closed: self.replace(index, key, submission),
            }),
            Target::Open => {
                self.open_new(key, submission);
                Some(Stored {
                    triangles,
                    closed: Vec::new(),
                })
            }
        }
    }

    /// The bucket this submission belongs in, or `Open` when it needs one of its
    /// own.
    ///
    /// A blended submission is only ever offered the most recent bucket; a
    /// cut-out submission is offered every open bucket with its key and stratum,
    /// earliest first, so that a full bucket is only closed when no other bucket
    /// can take the geometry.
    fn target(&self, key: Key, submission: &Batch) -> Target {
        if key.class == Class::Blended {
            let Some(last) = self.open.last() else {
                return Target::Open;
            };
            if last.key != key || last.stride != submission.stride {
                return Target::Open;
            }
            let index = self.open.len().saturating_sub(1);
            return if self.has_room(index, submission) {
                Target::Join(index)
            } else {
                Target::Replace(index)
            };
        }
        let mut matching = None;
        for (index, bucket) in self.open.iter().enumerate() {
            if bucket.key != key || bucket.stride != submission.stride {
                continue;
            }
            if self.has_room(index, submission) {
                return Target::Join(index);
            }
            if matching.is_none() {
                matching = Some(index);
            }
        }
        matching.map_or(Target::Open, Target::Replace)
    }

    /// Whether the bucket at that index can take the submission without passing
    /// a capacity.
    ///
    /// The vertex capacity counts vertices, while a submission carries bytes, so
    /// the two are compared through the stride.
    fn has_room(&self, index: usize, submission: &Batch) -> bool {
        self.open.get(index).is_some_and(|bucket| {
            bucket
                .vertex_count()
                .saturating_add(vertices_of(submission))
                <= self.vertex_capacity
                && bucket
                    .indices
                    .len()
                    .saturating_add(submission.indices.len())
                    <= self.index_capacity
        })
    }

    /// Copies one submission into the bucket at that index, rebasing its indices
    /// onto the vertices already there.
    fn absorb(&mut self, index: usize, submission: &Batch) {
        let Some(bucket) = self.open.get_mut(index) else {
            return;
        };
        let base = count(bucket.vertex_count());
        bucket.vertices.extend_from_slice(&submission.vertices);
        bucket.indices.extend(
            submission
                .indices
                .iter()
                .map(|corner| corner.saturating_add(base)),
        );
        bucket.triangles = bucket.triangles.saturating_add(submission.triangles());
    }

    /// Closes the bucket at that index and opens a fresh one for the same key.
    ///
    /// Both the closing and the opening are counted: the frame gains a draw
    /// either way.
    fn replace(&mut self, index: usize, key: Key, submission: &Batch) -> Vec<Bucket> {
        let closed = self.close_up_to(index);
        self.open_new(key, submission);
        closed
    }

    /// Opens a bucket holding this submission alone.
    fn open_new(&mut self, key: Key, submission: &Batch) {
        self.stats.buckets = self.stats.buckets.saturating_add(1);
        self.open.push(Bucket {
            key,
            stride: submission.stride,
            vertices: submission.vertices.clone(),
            indices: submission.indices.clone(),
            triangles: submission.triangles(),
        });
    }

    /// Closes every open bucket up to and including `index`, in opening order.
    ///
    /// A closed bucket is handed to the caller to draw, and a bucket may only be
    /// drawn after everything that was opened before it: a blended bucket is
    /// composited onto what the frame already holds, so an opaque bucket that
    /// arrived earlier has to be there first. Cut-out buckets stay open across
    /// non-consecutive runs, which is why this closes a range rather than one
    /// bucket.
    fn close_up_to(&mut self, index: usize) -> Vec<Bucket> {
        let take = (index + 1).min(self.open.len());
        let later = self.open.split_off(take);
        let closed = core::mem::replace(&mut self.open, later);
        self.stats.draws = self.stats.draws.saturating_add(count(closed.len()));
        closed
    }
}

/// What storing one submission did.
struct Stored {
    /// Triangles the bucket now holds from this submission.
    triangles: usize,
    /// The buckets that had to close to make room, in opening order.
    closed: Vec<Bucket>,
}

/// Where one submission belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    /// An open bucket with room for it.
    Join(usize),
    /// An open bucket that has to close first, replaced by a fresh one.
    Replace(usize),
    /// No open bucket can take it.
    Open,
}

/// Whether a submission can be concatenated with others at all.
///
/// The stride has to be non-zero and has to divide the vertex span exactly, and
/// the index list has to be a whole number of triangles with something to draw.
fn drawable(submission: &Batch) -> bool {
    let stride = submission.stride as usize;
    stride > 0
        && !submission.vertices.is_empty()
        && submission.vertices.len().is_multiple_of(stride)
        && !submission.indices.is_empty()
        && submission.indices.len().is_multiple_of(3)
}

/// A triangle count as a counter, saturating rather than wrapping.
fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// How many whole vertices a submission carries.
///
/// A stride of zero has no vertices, which the largest possible count expresses:
/// such a submission is refused by [`drawable`] before either capacity is
/// compared.
fn vertices_of(submission: &Batch) -> usize {
    submission
        .vertices
        .len()
        .checked_div(submission.stride as usize)
        .unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIP: [i32; 4] = [0, 0, 640, 480];
    const STRIDE: u32 = 32;

    /// A key on that page, with the given class and the default clip rectangle.
    fn key(page: u32, class: Class) -> Key {
        Key {
            page,
            class,
            clip: CLIP,
        }
    }

    /// A mesh submission: `triangles` triangles, each corner its own vertex.
    fn mesh(triangles: usize) -> Batch {
        let corners = triangles * 3;
        Batch {
            vertices: vec![0_u8; corners * STRIDE as usize],
            stride: STRIDE,
            indices: (0..corners)
                .map(|corner| u32::try_from(corner).expect("a corner index"))
                .collect(),
        }
    }

    /// A batcher with room for `vertices` vertices and three indices a vertex.
    fn roomy(vertices: usize) -> Batcher {
        Batcher::new(vertices, vertices * 3)
    }

    #[test]
    fn the_default_capacities_are_the_largest_a_16_bit_index_names() {
        assert_eq!(DEFAULT_VERTEX_CAPACITY, 65_535);
        assert_eq!(DEFAULT_INDEX_CAPACITY, DEFAULT_VERTEX_CAPACITY * 3);
        assert_eq!(DEFAULT_INDEX_CAPACITY, 196_605);
    }

    #[test]
    fn only_cutout_geometry_is_order_free() {
        assert!(Batcher::is_order_free(Class::Cutout));
        assert!(!Batcher::is_order_free(Class::Blended));
    }

    #[test]
    fn consecutive_cutout_submissions_share_one_bucket() {
        let mut batcher = roomy(1024);
        let key = key(7, Class::Cutout);
        let first = batcher.push(key, &mesh(2));
        assert_eq!(first.stored_triangles, 2);
        assert!(first.ready.is_empty(), "nothing has to be drawn yet");
        let second = batcher.push(key, &mesh(1));
        assert_eq!(second.stored_triangles, 1);
        assert!(second.ready.is_empty());
        assert_eq!(batcher.open_buckets(), 1);

        let flushed = batcher.flush();
        assert_eq!(flushed.len(), 1);
        let bucket = &flushed[0];
        assert_eq!(bucket.key(), key);
        assert_eq!(bucket.stride(), STRIDE);
        assert_eq!(bucket.triangles(), 3);
        assert_eq!(bucket.vertex_count(), 9);
        assert_eq!(bucket.indices().len(), 9);
        // The second submission's corners are rebased onto the first's vertices.
        assert_eq!(bucket.indices(), &[0, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(bucket.vertices().len(), 9 * STRIDE as usize);
        assert_eq!(batcher.open_buckets(), 0);
    }

    #[test]
    fn consecutive_blended_submissions_share_one_bucket() {
        let mut batcher = roomy(1024);
        let key = key(7, Class::Blended);
        batcher.push(key, &mesh(2));
        let second = batcher.push(key, &mesh(1));
        assert!(second.ready.is_empty());
        assert_eq!(batcher.open_buckets(), 1);
        let flushed = batcher.flush();
        assert_eq!(flushed[0].triangles(), 3);
        assert_eq!(flushed[0].key(), key);
    }

    #[test]
    fn a_blended_bucket_is_not_joined_after_another_key() {
        let mut batcher = roomy(1024);
        let blended = key(7, Class::Blended);
        let other = key(8, Class::Blended);
        batcher.push(blended, &mesh(2));
        // A different blended key closes the first bucket and is drawn now.
        let second = batcher.push(other, &mesh(1));
        assert_eq!(second.ready.len(), 1, "the closed bucket is ready");
        assert_eq!(second.ready[0].key(), blended);
        assert_eq!(second.ready[0].triangles(), 2);

        // The same key again closes the bucket the frame moved past - it may
        // never be joined again - and opens a new one.
        let third = batcher.push(blended, &mesh(3));
        assert_eq!(third.ready.len(), 1);
        assert_eq!(third.ready[0].key(), other);
        assert_eq!(third.ready[0].triangles(), 1);
        assert_eq!(third.stored_triangles, 3);
        assert_eq!(batcher.stats().draws, 2);
        assert_eq!(
            second.ready[0].triangles(),
            2,
            "the first blended bucket stays at what it held"
        );
        assert_eq!(batcher.open_buckets(), 1);

        let flushed = batcher.flush();
        assert_eq!(flushed.len(), 1);
        assert_eq!(flushed[0].key(), blended);
        assert_eq!(flushed[0].triangles(), 3);
    }

    #[test]
    fn a_cutout_submission_joins_a_bucket_that_is_not_the_most_recent() {
        let mut batcher = roomy(1024);
        let first = key(7, Class::Cutout);
        let second = key(8, Class::Cutout);
        batcher.push(first, &mesh(2));
        batcher.push(second, &mesh(1));
        let third = batcher.push(first, &mesh(3));
        assert!(third.ready.is_empty(), "no cut-out bucket has to close");
        assert_eq!(third.stored_triangles, 3);
        assert_eq!(batcher.open_buckets(), 2);

        let flushed = batcher.flush();
        // Opening order, and the first bucket took both submissions.
        assert_eq!(flushed.len(), 2);
        assert_eq!(flushed[0].key(), first);
        assert_eq!(flushed[0].triangles(), 5);
        assert_eq!(flushed[1].key(), second);
        assert_eq!(flushed[1].triangles(), 1);
    }

    #[test]
    fn a_blended_submission_after_a_cutout_one_opens_its_own_bucket() {
        let mut batcher = roomy(1024);
        let cutout = key(7, Class::Cutout);
        let blended = key(7, Class::Blended);
        batcher.push(cutout, &mesh(2));
        let second = batcher.push(blended, &mesh(1));
        assert!(
            second.ready.is_empty(),
            "a cut-out bucket never closes early"
        );
        assert_eq!(batcher.open_buckets(), 2);
        // And the blended bucket is the most recent one, so it closes when a
        // different key arrives after it.
        let third = batcher.push(cutout, &mesh(1));
        // Closing the blended bucket closes the opaque one that was opened
        // before it first, so the frame is composited back to front.
        assert_eq!(third.ready.len(), 2);
        assert_eq!(third.ready[0].key(), cutout);
        assert_eq!(third.ready[1].key(), blended);
        assert_eq!(third.stored_triangles, 1);
    }

    #[test]
    fn capacity_closes_a_bucket_and_reopens_the_same_key() {
        // Room for six vertices, which is two triangles of three corners.
        let mut batcher = roomy(6);
        let key = key(7, Class::Cutout);
        assert!(batcher.push(key, &mesh(1)).ready.is_empty());
        assert!(batcher.push(key, &mesh(1)).ready.is_empty());
        let third = batcher.push(key, &mesh(1));
        assert_eq!(third.stored_triangles, 1);
        assert_eq!(third.ready.len(), 1, "the full bucket closes first");
        assert_eq!(third.ready[0].key(), key);
        assert_eq!(third.ready[0].triangles(), 2);
        assert_eq!(batcher.open_buckets(), 1);

        let flushed = batcher.flush();
        assert_eq!(flushed.len(), 1);
        assert_eq!(flushed[0].triangles(), 1);
        assert_eq!(batcher.stats().draws, 2);
        assert_eq!(batcher.stats().buckets, 2);
        assert_eq!(batcher.stats().absorbed_triangles, 3);
    }

    #[test]
    fn a_submission_larger_than_the_capacity_is_rejected() {
        let mut batcher = roomy(6);
        let key = key(7, Class::Cutout);
        let accepted = batcher.push(key, &mesh(3));
        assert_eq!(accepted, Accepted::default());
        assert_eq!(batcher.open_buckets(), 0);
        assert_eq!(batcher.stats().buckets, 0);
        assert_eq!(batcher.stats().absorbed_triangles, 0);
        assert_eq!(batcher.stats().forwarded_triangles, 3);
        assert!(batcher.flush().is_empty());
    }

    #[test]
    fn a_submission_whose_stride_does_not_span_whole_vertices_is_rejected() {
        let mut batcher = roomy(1024);
        let odd = Batch {
            vertices: vec![0_u8; 7],
            stride: 4,
            indices: vec![0, 1, 2],
        };
        assert_eq!(
            batcher.push(key(7, Class::Cutout), &odd),
            Accepted::default()
        );
        let no_stride = Batch {
            vertices: vec![0_u8; 8],
            stride: 0,
            indices: vec![0, 1, 2],
        };
        assert_eq!(
            batcher.push(key(7, Class::Cutout), &no_stride),
            Accepted::default()
        );
        assert_eq!(batcher.stats().forwarded_triangles, 2);
        assert_eq!(batcher.open_buckets(), 0);
    }

    #[test]
    fn a_submission_whose_indices_are_not_whole_triangles_is_rejected() {
        let mut batcher = roomy(1024);
        let ragged = Batch {
            vertices: vec![0_u8; 4 * STRIDE as usize],
            stride: STRIDE,
            indices: vec![0, 1, 2, 3],
        };
        assert_eq!(
            batcher.push(key(7, Class::Cutout), &ragged),
            Accepted::default()
        );
        assert_eq!(batcher.stats().forwarded_triangles, 1);
        assert_eq!(batcher.open_buckets(), 0);
    }

    #[test]
    fn an_empty_submission_is_not_stored() {
        let mut batcher = roomy(1024);
        let empty = Batch {
            vertices: Vec::new(),
            stride: STRIDE,
            indices: Vec::new(),
        };
        assert_eq!(
            batcher.push(key(7, Class::Cutout), &empty),
            Accepted::default()
        );
        assert_eq!(batcher.open_buckets(), 0);
        assert_eq!(batcher.stats(), Stats::default());
    }

    #[test]
    fn a_rejected_submission_still_closes_the_blended_bucket_it_interrupts() {
        let mut batcher = roomy(1024);
        let blended = key(7, Class::Blended);
        batcher.push(blended, &mesh(2));
        let odd = Batch {
            vertices: vec![0_u8; 7],
            stride: 4,
            indices: vec![0, 1, 2],
        };
        let accepted = batcher.push(key(8, Class::Blended), &odd);
        assert_eq!(accepted.stored_triangles, 0);
        assert_eq!(accepted.ready.len(), 1, "the blended bucket is drawn first");
        assert_eq!(accepted.ready[0].triangles(), 2);
        assert_eq!(batcher.stats().forwarded_triangles, 1);
        assert_eq!(batcher.open_buckets(), 0);
    }

    #[test]
    fn a_page_and_a_clip_rectangle_are_part_of_the_key() {
        let mut batcher = roomy(1024);
        batcher.push(key(7, Class::Cutout), &mesh(1));
        batcher.push(key(8, Class::Cutout), &mesh(1));
        let other_clip = Key {
            page: 7,
            class: Class::Cutout,
            clip: [0, 0, 320, 240],
        };
        batcher.push(other_clip, &mesh(1));
        assert_eq!(batcher.open_buckets(), 3);
        assert_eq!(batcher.flush().len(), 3);
    }

    #[test]
    fn flush_returns_the_buckets_in_opening_order() {
        let mut batcher = roomy(1024);
        // Cut-out buckets stay open, so all three are flushed at once, in the
        // order they were opened rather than the order they were last used.
        batcher.push(key(1, Class::Cutout), &mesh(1));
        batcher.push(key(2, Class::Cutout), &mesh(1));
        batcher.push(key(3, Class::Cutout), &mesh(1));
        batcher.push(key(1, Class::Cutout), &mesh(1));
        let flushed = batcher.flush();
        let pages: Vec<u32> = flushed.iter().map(|bucket| bucket.key().page).collect();
        assert_eq!(pages, vec![1, 2, 3]);
        assert_eq!(flushed[0].triangles(), 2);
        assert!(batcher.flush().is_empty(), "a flush is not repeated");
    }

    #[test]
    fn stats_after_a_mixed_sequence() {
        let mut batcher = roomy(1024);
        batcher.push(key(1, Class::Cutout), &mesh(2));
        batcher.push(key(2, Class::Blended), &mesh(1));
        // A different blended key closes the blended bucket.
        batcher.push(key(3, Class::Blended), &mesh(1));
        batcher.note_forwarded(5);
        assert_eq!(
            batcher.stats(),
            Stats {
                buckets: 3,
                // The blended bucket closes together with the opaque one opened
                // before it, which is what keeps the frame back to front.
                draws: 2,
                absorbed_triangles: 4,
                forwarded_triangles: 5,
            }
        );
        // Only the last blended bucket is still open: the earlier two closed
        // together when the blended key changed.
        let flushed = batcher.flush();
        assert_eq!(flushed.len(), 1);
        assert_eq!(
            batcher.stats(),
            Stats {
                buckets: 3,
                draws: 3,
                absorbed_triangles: 4,
                forwarded_triangles: 5,
            }
        );
    }

    #[test]
    fn a_large_frame_becomes_a_handful_of_draws() {
        let mut batcher = Batcher::new(DEFAULT_VERTEX_CAPACITY, DEFAULT_INDEX_CAPACITY);
        let mut drawn: Vec<Bucket> = Vec::new();
        for index in 0..2000 {
            let accepted = batcher.push(key(index % 4, Class::Cutout), &mesh(50));
            assert_eq!(accepted.stored_triangles, 50);
            drawn.extend(accepted.ready);
        }
        let flushed = batcher.flush();
        let total: usize = drawn
            .iter()
            .chain(flushed.iter())
            .map(Bucket::triangles)
            .sum();
        assert_eq!(total, 100_000, "every triangle is drawn exactly once");
        assert_eq!(batcher.stats().absorbed_triangles, 100_000);
        assert_eq!(batcher.stats().forwarded_triangles, 0);
        assert_eq!(batcher.stats().draws as usize, drawn.len() + flushed.len());
        assert!(
            batcher.stats().draws < 20,
            "2000 submissions became {} draws",
            batcher.stats().draws
        );
        assert_eq!(batcher.open_buckets(), 0);
    }
    #[test]
    fn an_interleaved_frame_is_drawn_back_to_front() {
        // The engine may interleave an opaque page with a blended one: cut-out, then
        // blended over it, then the opaque page again. Whatever the order, the
        // blended layer must never be composited before the surface behind it.
        let mut batcher = roomy(1024);
        let opaque = key(7, Class::Cutout);
        let layer = key(9, Class::Blended);
        let mut drawn = Vec::new();

        drawn.extend(batcher.push(opaque, &mesh(2)).ready);
        drawn.extend(batcher.push(layer, &mesh(1)).ready);
        assert!(
            drawn.is_empty(),
            "nothing is drawn while the order still holds"
        );

        // The opaque page again, after a blended layer. The layer may not be joined
        // by anything else, so it closes - and with it the opaque bucket opened
        // before it, which is what keeps the compositing order.
        drawn.extend(batcher.push(opaque, &mesh(1)).ready);
        assert_eq!(
            drawn.iter().map(|b| b.key().page).collect::<Vec<u32>>(),
            vec![7, 9],
            "the opaque run is drawn, then the layer"
        );

        // The rest of the frame: a fresh opaque run and a second layer.
        drawn.extend(batcher.push(key(11, Class::Blended), &mesh(1)).ready);
        drawn.extend(batcher.flush());

        let order: Vec<(u32, Class)> = drawn
            .iter()
            .map(|bucket| (bucket.key().page, bucket.key().class))
            .collect();
        assert_eq!(
            order,
            vec![
                (7, Class::Cutout),
                (9, Class::Blended),
                (7, Class::Cutout),
                (11, Class::Blended),
            ],
            "every draw follows submission order: an interleaved layer ends the run"
        );
        assert_eq!(drawn[0].triangles(), 2, "the first opaque run");
        assert_eq!(drawn[1].triangles(), 1);
        assert_eq!(drawn[2].triangles(), 1, "the second opaque run");
        assert_eq!(drawn[3].triangles(), 1);
    }
}

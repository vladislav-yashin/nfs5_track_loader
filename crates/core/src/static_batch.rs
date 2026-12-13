//! Consecutive, verified static draws only. Never sort across the native
//! sequence. Callers must drain before issuing fallback or changing state.

use std::{num::NonZeroU64, ops::Range};

/// Opaque epochs minted by the live renderer once identity is verified.
/// A texture address or clip rectangle by itself is not a valid token.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RunKey {
    pub mapping: NonZeroU64,
    pub pass: NonZeroU64,
    pub material: NonZeroU64,
    pub target: NonZeroU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Push {
    Queued,
    DrainThenRetry,
    Native,
}

#[derive(Debug)]
pub struct OrderedRun {
    key: Option<RunKey>,
    indices: Vec<u32>,
    // Never use a package-supplied count as the reservation size.
    cap: usize,
}

impl OrderedRun {
    pub fn new(max_indices: usize) -> Option<Self> {
        (3..=1_048_576).contains(&max_indices).then_some(Self {
            key: None,
            indices: Vec::new(),
            cap: max_indices,
        })
    }

    /// Convert one draw's local u16 indices to absolute u32 indices.
    /// No state change on failure; a caller must replay the group natively
    /// only after draining all previously accepted commands.
    pub fn push(&mut self, key: RunKey, vertices: Range<usize>, local: &[u16]) -> Push {
        let valid = !local.is_empty()
            && local.len().is_multiple_of(3)
            && local.len() <= self.cap
            && !vertices.is_empty()
            && vertices.end <= i32::MAX as usize
            && local.iter().all(|&i| usize::from(i) < vertices.len());
        if !valid {
            return if self.indices.is_empty() {
                Push::Native
            } else {
                Push::DrainThenRetry
            };
        }
        if self.key.is_some_and(|k| k != key) || local.len() > self.cap - self.indices.len() {
            return Push::DrainThenRetry;
        }
        self.key = Some(key);
        self.indices
            .extend(local.iter().map(|&i| vertices.start as u32 + u32::from(i)));
        Push::Queued
    }

    /// Consume current commands in order, and keep storage for the next run.
    pub fn drain(&mut self, mut submit: impl FnMut(RunKey, &[u32])) {
        if let Some(key) = self.key.take() {
            submit(key, &self.indices);
        }
        self.indices.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(material: u64) -> RunKey {
        RunKey {
            mapping: 1.try_into().unwrap(),
            pass: 2.try_into().unwrap(),
            material: material.try_into().unwrap(),
            target: 3.try_into().unwrap(),
        }
    }

    #[test]
    fn only_adjacent_equivalent_draws_share_one_run() {
        let mut batch = OrderedRun::new(9).unwrap();
        let mut consumed = Vec::new();
        assert_eq!(batch.push(key(1), 5..8, &[2, 0, 1]), Push::Queued);
        assert_eq!(batch.push(key(1), 70000..70003, &[0, 2, 1]), Push::Queued);
        assert_eq!(batch.push(key(2), 3..6, &[0, 1, 2]), Push::DrainThenRetry);
        batch.drain(|k, n| consumed.push((k, n.to_vec())));
        assert_eq!(batch.push(key(2), 3..6, &[0, 1, 2]), Push::Queued);
        assert_eq!(batch.push(key(1), 9..12, &[1, 2, 0]), Push::DrainThenRetry);
        batch.drain(|k, n| consumed.push((k, n.to_vec())));
        assert_eq!(
            consumed,
            [
                (key(1), vec![7, 5, 6, 70000, 70002, 70001]),
                (key(2), vec![3, 4, 5]),
            ]
        );
    }

    #[test]
    fn partial_groups_and_native_fallback_force_a_boundary() {
        let mut batch = OrderedRun::new(3).unwrap();
        assert_eq!(batch.push(key(1), 9..12, &[0, 1, 2]), Push::Queued);
        assert_eq!(batch.push(key(1), 3..6, &[0, 1, 2]), Push::DrainThenRetry);
        assert_eq!(batch.push(key(1), 3..6, &[0, 1, 3]), Push::DrainThenRetry);
        batch.drain(|_, n| assert_eq!(n, [9, 10, 11]));
        assert_eq!(batch.push(key(1), 3..6, &[0, 1, 3]), Push::Native);
        assert_eq!(
            batch.push(
                RunKey {
                    pass: 4.try_into().unwrap(),
                    ..key(1)
                },
                3..6,
                &[0, 1, 2]
            ),
            Push::Queued
        );
    }
}

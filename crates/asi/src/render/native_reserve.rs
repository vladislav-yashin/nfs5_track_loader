//! An offline model of spare capacity in the verified DX11 triangle queue.
//! A future fast path may use this only while the driver thread owns the
//! active queue and no call can change batch topology, pointers or state.
//! This module does not read or modify live driver memory.

#[derive(Clone, Copy, Debug)]
pub(super) struct QueueSnapshot {
    pub state_dirty: bool,
    pub topology_matches: bool,
    pub vertex_begin: usize,
    pub vertex_end: usize,
    pub index_begin: usize,
    pub index_end: usize,
}

const VERTEX_BYTES: usize = 40;
const INDEX_BYTES: usize = 2;
const VERTICES: usize = 0x4000;
const INDICES: usize = 0xc000;
const CORNERS: usize = 3;

pub(super) fn consecutive_triangles(queue: QueueSnapshot) -> usize {
    if queue.state_dirty || !queue.topology_matches {
        return 0;
    }
    let Some(vertices) = used(queue.vertex_begin, queue.vertex_end, VERTEX_BYTES, VERTICES) else {
        return 0;
    };
    let Some(indices) = used(queue.index_begin, queue.index_end, INDEX_BYTES, INDICES) else {
        return 0;
    };
    ((VERTICES - vertices) / CORNERS).min((INDICES - indices) / CORNERS)
}

fn used(begin: usize, end: usize, width: usize, capacity: usize) -> Option<usize> {
    let len = end.checked_sub(begin)?;
    (begin != 0 && len <= capacity * width && len.is_multiple_of(width)).then_some(len / width)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(v: usize, i: usize) -> QueueSnapshot {
        QueueSnapshot {
            state_dirty: false,
            topology_matches: true,
            vertex_begin: 0x20000,
            vertex_end: 0x20000 + v * VERTEX_BYTES,
            index_begin: 0xa0000,
            index_end: 0xa0000 + i * INDEX_BYTES,
        }
    }

    #[test]
    fn exact_boundary_is_allowed_but_a_partial_triangle_is_not() {
        assert_eq!(consecutive_triangles(queue(0, 0)), 5461);
        assert_eq!(consecutive_triangles(queue(VERTICES - 3, 0)), 1);
        assert_eq!(consecutive_triangles(queue(0, INDICES - 3)), 1);
        assert_eq!(consecutive_triangles(queue(VERTICES - 2, 0)), 0);
        assert_eq!(consecutive_triangles(queue(0, INDICES - 2)), 0);
    }

    #[test]
    fn unknown_and_dirty_state_go_native() {
        let q = queue(2, 3);
        for unknown in [
            QueueSnapshot {
                state_dirty: true,
                ..q
            },
            QueueSnapshot {
                topology_matches: false,
                ..q
            },
            QueueSnapshot {
                vertex_begin: 0,
                ..q
            },
            QueueSnapshot {
                index_end: q.index_begin - 1,
                ..q
            },
            QueueSnapshot {
                vertex_end: q.vertex_end - 1,
                ..q
            },
            QueueSnapshot {
                index_end: q.index_end + 1,
                ..q
            },
            queue(VERTICES + 1, 0),
            queue(0, INDICES + 1),
        ] {
            assert_eq!(consecutive_triangles(unknown), 0);
        }
    }

    #[test]
    fn run_length_matches_the_per_triangle_capacity_checks() {
        for v in [0, 1, 2, 3, 8, 513, VERTICES - 4, VERTICES - 1, VERTICES] {
            for i in [0, 1, 2, 3, 16, 2007, INDICES - 4, INDICES - 1, INDICES] {
                let mut native = 0;
                let (mut vertex_count, mut index_count) = (v, i);
                while vertex_count + 3 <= VERTICES && index_count + 3 <= INDICES {
                    native += 1;
                    vertex_count += 3;
                    index_count += 3;
                }
                assert_eq!(consecutive_triangles(queue(v, i)), native);
            }
        }
    }
}

//! Offline model of the native vertex append path. No GPU calls and no live
//! driver state; keep format, order and all untouched vertex bytes.

#[derive(Clone, Copy, Debug)]
pub(super) struct AppendState<'a> {
    pub words: usize,
    pub depth_bias: f32,
    pub force_white: bool,
    pub fog_table: Option<&'a [u8; 256]>,
}

/// Append triangle corners without deduplication. Rejection writes nothing.
pub(super) fn append(
    input: &[u32],
    indices: &[i32],
    state: AppendState<'_>,
    output: &mut [[u32; 10]],
    output_indices: &mut [u16],
    base: usize,
) -> Option<usize> {
    let count = indices.len();
    if !state.depth_bias.is_finite()
        || !matches!(state.words, 8 | 10)
        || count == 0
        || !count.is_multiple_of(3)
        || !input.len().is_multiple_of(state.words)
        || base.checked_add(count)? > usize::from(u16::MAX) + 1
        || output.len() < count
        || output_indices.len() < count
    {
        return None;
    }
    let num_source = input.len() / state.words;
    if indices.iter().any(|&i| i < 0 || i as usize >= num_source) {
        return None;
    }
    match state.words {
        8 => copy::<8>(input, indices, state, output, output_indices, base),
        10 => copy::<10>(input, indices, state, output, output_indices, base),
        _ => unreachable!(),
    }
    Some(count)
}

fn copy<const WORDS: usize>(
    input: &[u32],
    indices: &[i32],
    state: AppendState<'_>,
    output: &mut [[u32; 10]],
    output_indices: &mut [u16],
    base: usize,
) {
    for (corner, ((&i, out), out_idx)) in indices.iter().zip(output).zip(output_indices).enumerate()
    {
        let start = i as usize * WORDS;
        out[..WORDS].copy_from_slice(&input[start..start + WORDS]);
        out[WORDS..].fill(0);
        out[2] = (f32::from_bits(out[2]) + state.depth_bias).to_bits();
        if state.force_white {
            out[4] = u32::MAX;
        }
        if let Some(table) = state.fog_table {
            out[5] = u32::from(table[fog_index(f32::from_bits(out[2]))]) << 24;
        }
        *out_idx = (base + corner) as u16;
    }
}

fn fog_index(z: f32) -> usize {
    let scaled = z * 255.0;
    if !scaled.is_finite() || scaled < 0.5 {
        // Native rounding gives a value clipped to zero for negative depths
        // and returns zero for non-finite arguments.
        return 0;
    }
    // Values outside the native round-to-i32 routine's representable range
    // are treated as zero by the native error path.
    if scaled >= 2147483648.0 {
        return 0;
    }
    if scaled >= 255.0 {
        return 255;
    }
    let lower = scaled as u32;
    (lower + u32::from(scaled - lower as f32 >= 0.5)) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_shared_and_sparse_indices_in_original_corner_order() {
        for words in [8, 10] {
            let input: Vec<u32> = (0..words * 32)
                .map(|i| (i as f32 + 0.125).to_bits())
                .collect();
            let indices = [31, 0, 3, 5, 5, 0];
            let mut out = [[0xdead_beef; 10]; 7];
            let mut idx = [0; 7];
            let state = AppendState {
                words,
                depth_bias: 0.25,
                force_white: true,
                fog_table: None,
            };
            assert_eq!(
                append(&input, &indices, state, &mut out, &mut idx, 16370),
                Some(6)
            );
            for (p, i) in indices.into_iter().enumerate() {
                let v0 = &input[i as usize * words..][..words];
                let v1 = out[p];
                assert_eq!(&v1[..2], &v0[..2]);
                assert_eq!(v1[2], (f32::from_bits(v0[2]) + 0.25).to_bits());
                assert_eq!(v1[3], v0[3]);
                assert_eq!(v1[4], u32::MAX);
                assert_eq!(&v1[5..words], &v0[5..]);
                assert!(v1[words..].iter().all(|&x| x == 0));
                assert_eq!(idx[p], 16370 + p as u16);
            }
            assert_eq!(out[6], [0xdead_beef; 10]);
        }
    }

    #[test]
    fn fog_replaces_the_specular_word_and_rounds_the_cell_index() {
        let table: [u8; 256] =
            std::array::from_fn(|i| (i as u8).wrapping_mul(151).wrapping_add(17));
        let mut input = [0; 8 * 4];
        for (i, z) in [-0.5_f32, 0.5, 0.499, 1.5].into_iter().enumerate() {
            input[i * 8 + 2] = z.to_bits();
            input[i * 8 + 5] = 0x0102_0304;
        }
        let state = AppendState {
            words: 8,
            depth_bias: 0.0,
            force_white: false,
            fog_table: Some(&table),
        };
        let mut out = [[0; 10]; 6];
        let mut out_i = [0; 6];
        assert_eq!(
            append(&input, &[0, 1, 2, 3, 2, 0], state, &mut out, &mut out_i, 0),
            Some(6)
        );
        for (vertex, cell) in out.iter().zip([0, 128, 127, 255, 127, 0]) {
            assert_eq!(vertex[5], u32::from(table[cell]) << 24);
        }
    }
    #[test]
    fn unsupported_or_invalid_submissions_are_transactional() {
        let plain = AppendState {
            words: 8,
            depth_bias: 0.0,
            force_white: false,
            fog_table: None,
        };
        let rejected = [
            (plain, [0, 0, -1], 0),
            (plain, [0, 0, 1], 0),
            (plain, [0, 0, 0], usize::MAX),
            (plain, [0, 0, 0], 65534),
            (
                AppendState {
                    depth_bias: f32::NAN,
                    ..plain
                },
                [0, 0, 0],
                0,
            ),
            (AppendState { words: 9, ..plain }, [0, 0, 0], 0),
        ];
        for (state, i, base) in rejected {
            let mut out = [[42; 10]; 3];
            let mut idx = [23; 3];
            assert_eq!(append(&[0; 8], &i, state, &mut out, &mut idx, base), None);
            assert_eq!(out, [[42; 10]; 3]);
            assert_eq!(idx, [23; 3]);
        }
    }
}

/// A bounded, allocation-free candidate for local reuse of *final* vertices.
/// Capacity is reserved for the expanded draw so probing can always miss
/// safely. Index count/order and all expanded bytes stay unchanged.
#[cfg(test)]
fn compact_packed(
    input: &[[u32; 10]],
    output: &mut [[u32; 10]],
    indices: &mut [u16],
    base: usize,
) -> Option<usize> {
    if input.is_empty()
        || !input.len().is_multiple_of(3)
        || input.len() > 288
        || output.len() < input.len()
        || indices.len() < input.len()
        || base.checked_add(input.len())? > usize::from(u16::MAX) + 1
    {
        return None;
    }
    let mut table = [u16::MAX; 128];
    let mut written = 0;
    for (row, index) in input.iter().zip(indices) {
        let start = (row[0].wrapping_mul(0x9e37_79b9)
            ^ row[1].rotate_left(11).wrapping_mul(0x85eb_ca6b)
            ^ row[6].rotate_left(19)
            ^ row[7].wrapping_mul(0xc2b2_ae35))
            >> 25;
        let mut candidate = None;
        for probe in 0..4 {
            let at = (start as usize + probe) & 127;
            let old = usize::from(table[at]);
            if table[at] == u16::MAX {
                table[at] = written as u16;
                break;
            }
            if &output[old] == row {
                candidate = Some(old);
                break;
            }
        }
        let local = candidate.unwrap_or_else(|| {
            let i = written;
            output[i] = *row;
            written += 1;
            i
        });
        *index = (base + local) as u16;
    }
    Some(written)
}

#[cfg(test)]
#[test]
fn compact_packed_round_trips_order_and_ignores_collisions() {
    // All share a hash and differ in a field that cannot be discarded.
    let rows: Vec<_> = (0..288)
        .map(|i| {
            let mut row = [0; 10];
            row[5] = [1, 2, 3, 4, 5, 6, 1, 3][i % 8];
            row
        })
        .collect();
    let mut vertices = [[0; 10]; 288];
    let mut indices = [0; 288];
    let n = compact_packed(&rows, &mut vertices, &mut indices, 101).unwrap();
    assert!(n > 6 && n < 288);
    for (source, &index) in rows.iter().zip(&indices) {
        assert_eq!(*source, vertices[usize::from(index) - 101]);
    }
    let sentinel = indices;
    assert!(compact_packed(&rows, &mut vertices, &mut indices, usize::MAX).is_none());
    assert_eq!(sentinel, indices);
}

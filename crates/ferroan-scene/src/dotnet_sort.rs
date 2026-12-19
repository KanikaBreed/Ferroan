// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from
//   src/libraries/System.Private.CoreLib/src/System/Collections/Generic/ArraySortHelper.cs
//     (ArraySortHelper<T>.Sort(Span<T>, Comparison<T>), IntrospectiveSort,
//     IntroSort, PickPivotAndPartition, HeapSort, DownHeap, InsertionSort and
//     SwapIfGreater)
//   src/libraries/System.Private.CoreLib/src/System/Array.cs
//     (Array.IntrosortSizeThreshold)
//   dotnet/runtime @ 145807f53251a716459278d9481304bb98378956 (release/10.0,
//     the .NET 10.0.15 runtime this row's oracle runs on)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! .NET's introspective sort, the order `Array.Sort<T>(T[])` gives.
//!
//! `LLRAW.SaveStream` (`FileLoaders/LLRAW.cs` 71) orders its lookup table with
//! `Array.Sort<HeightmapLookupValue>`, and the order is not cosmetic: several
//! table entries answer the same height (every encoding of a product has one
//! entry), `Array.Sort` is not stable, and which of the equal entries the
//! save's binary search lands on decides the bytes the save writes. The
//! recording in `fixtures/llraw` pins the arrangement the pin's runtime leaves
//! the table in, and this port is what reproduces it. A stable `sort_by` does
//! not: the algorithm is unstable, its partition scan swaps elements whose
//! keys compare equal, and the probe's own arrangement is what the port is
//! compared against ([docs/found/Q731.md](../../../docs/found/Q731.md) records
//! the measurement).
//!
//! This is the same engine [`ferroan_scripting`]'s `functions::dotnet_sort`
//! carries for `llListSort`, ported from the same runtime file at the same
//! revision; the scripting port keeps a `SortFailure` because its comparators
//! derive from script data and the C# scans are unbounded. This module's only
//! comparator is `float.CompareTo` over the table's finite heights, which is a
//! total preorder, and the scans below stay inside the partition because of
//! it: an element compares Equal against itself, so the left scan stops at the
//! parked pivot's own slot at the latest, and the median of the three leaves
//! the smallest of them at slot 0, which antisymmetry orders against the
//! pivot, so the right scan stops at slot 0 at the latest. The C# scans carry
//! no bounds check either; a comparator that is not a total preorder walks one
//! of them off the end there, and this port would panic on it instead of
//! answering the `ArgumentException` .NET rethrows. Carrying the two ports
//! rather than sharing one engine, and what would revisit it, is
//! [D-Q731](../../../docs/decisions/D-Q731-scene-carries-its-own-introsort.md).
//!
//! # The shape it keeps
//!
//! Every constant and every step of the C# is kept, because the order depends
//! on all of them and not only on the comparator:
//!
//! * `IntrospectiveSort` sorts only when the span is longer than one, so a
//!   zero or one element slice is returned untouched and no comparison is made
//!   at all.
//! * The depth limit is `2 * (BitOperations.Log2(n) + 1)`, where `Log2` is the
//!   index of the highest set bit, so `2 * (floor(log2(n)) + 1)`.
//! * A partition of [`INTROSORT_SIZE_THRESHOLD`] elements or fewer stops there:
//!   exactly two and exactly three elements get their own one- and
//!   three-comparison swap ladders, and everything else in the range goes to
//!   insertion sort.
//! * A partition that runs its depth limit out goes to heap sort instead.
//! * The pivot is the median of the first, the middle and the last element,
//!   chosen by three `SwapIfGreater` calls that also partition those three, and
//!   it is parked at `hi - 1` for the whole two-ended scan.
//! * `SwapIfGreater` swaps only on `> 0`, so it leaves equal keys where they
//!   are — but the partition scan still swaps across them, which is where the
//!   instability comes from.
//!
//! Insertion and heap sort move an element out of a hole, which Rust expresses
//! with [`Clone`]. The lookup entries are two scalars, so no element is ever
//! copied expensively.

use std::cmp::Ordering;

/// `Array.IntrosortSizeThreshold`: a partition at or below this size stops at
/// insertion sort rather than at a pivot.
const INTROSORT_SIZE_THRESHOLD: usize = 16;

/// `ArraySortHelper<T>.Sort(Span<T>, Comparison<T>)` over the whole slice.
///
/// `compare` is the C# `Comparison<T>` delegate: it answers Less, Equal or
/// Greater for two elements, and it takes them by reference so the caller can
/// borrow the elements it sorts.
pub(crate) fn sort<T, F>(keys: &mut [T], mut compare: F)
where
    T: Clone,
    F: FnMut(&T, &T) -> Ordering,
{
    // `IntrospectiveSort` again only when the span is longer than one: nothing
    // is sorted and nothing is compared for a shorter slice.
    if keys.len() > 1 {
        intro_sort(keys, depth_limit(keys.len()), &mut compare);
    }
}

/// `2 * (BitOperations.Log2((uint)keys.Length) + 1)`, the depth limit
/// `IntrospectiveSort` hands to `IntroSort`.
fn depth_limit(length: usize) -> i32 {
    // Log2 of a uint is the index of the highest set bit, which is
    // floor(log2(length)) above zero. Taken on usize so a length past
    // u32::MAX cannot wrap; the callers bound the length before they sort.
    let log2 = usize::BITS - 1 - length.leading_zeros();
    debug_assert!(
        log2 >= 1,
        "the depth limit is only reached for a slice of more than one element"
    );
    2 * (log2 as i32 + 1)
}

/// `IntroSort`: the recursive body, written as the C# writes it — partition the
/// front, recurse into the tail, shrink the front and repeat.
fn intro_sort<T, F>(keys: &mut [T], mut depth_limit: i32, compare: &mut F)
where
    T: Clone,
    F: FnMut(&T, &T) -> Ordering,
{
    let mut partition_size = keys.len();
    while partition_size > 1 {
        if partition_size <= INTROSORT_SIZE_THRESHOLD {
            if partition_size == 2 {
                swap_if_greater(keys, compare, 0, 1);
                return;
            }
            if partition_size == 3 {
                swap_if_greater(keys, compare, 0, 1);
                swap_if_greater(keys, compare, 0, 2);
                swap_if_greater(keys, compare, 1, 2);
                return;
            }
            insertion_sort(&mut keys[..partition_size], compare);
            return;
        }

        if depth_limit == 0 {
            heap_sort(&mut keys[..partition_size], compare);
            return;
        }
        depth_limit -= 1;

        // The pivot is already in its final place, so only the front of the
        // partition needs another pass; the tail is the recursive call.
        let pivot = pick_pivot_and_partition(&mut keys[..partition_size], compare);
        intro_sort(&mut keys[pivot + 1..partition_size], depth_limit, compare);
        partition_size = pivot;
    }
}

/// `SwapIfGreater`: swap only when the first element is strictly greater, so
/// equal keys are left where they are.
fn swap_if_greater<T, F>(keys: &mut [T], compare: &mut F, i: usize, j: usize)
where
    T: Clone,
    F: FnMut(&T, &T) -> Ordering,
{
    // Both indexes are inside the slice by construction: the callers pass 0, 1
    // and 2 against a length of two or three, and 0, middle and hi against a
    // partition of at least sixteen.
    if compare(&keys[i], &keys[j]) == Ordering::Greater {
        keys.swap(i, j);
    }
}

/// `PickPivotAndPartition`: the median-of-three pivot parked at `hi - 1`, and
/// the two-ended scan that puts it where it belongs. Answers the index the
/// pivot ended at.
fn pick_pivot_and_partition<T, F>(keys: &mut [T], compare: &mut F) -> usize
where
    T: Clone,
    F: FnMut(&T, &T) -> Ordering,
{
    // The caller only reaches this above the threshold, so the slice holds at
    // least sixteen elements and `hi - 1` is above zero.
    debug_assert!(keys.len() >= INTROSORT_SIZE_THRESHOLD);
    let hi = keys.len() - 1;
    let middle = hi >> 1;

    // Sort lo, mid and hi appropriately, then pick mid as the pivot. The three
    // swaps also partition those three, which is why the scan below may start
    // at 0 and end at hi - 1.
    swap_if_greater(keys, compare, 0, middle);
    swap_if_greater(keys, compare, 0, hi);
    swap_if_greater(keys, compare, middle, hi);

    // C# takes the pivot by value here and parks it at hi - 1. Nothing in the
    // scan moves it: the left scan stops at it at the latest, the right scan
    // starts below it, and a swap needs left < right, so neither index reaches
    // it while a swap is possible. Holding the index is therefore the same as
    // holding the value.
    let pivot_at = hi - 1;
    keys.swap(middle, pivot_at);

    let mut left = 0isize;
    // C# sets `right = hi - 1` (`ArraySortHelper.cs` 196) and the scan's
    // `--right` lands on `hi - 2`, the first slot below the parked pivot. The
    // initialiser is therefore the pivot's own slot: starting one below it skips
    // `hi - 2` entirely, and an element there is never compared, so it stays on
    // the far side of the partition it does not belong to.
    let mut right = pivot_at as isize;
    // Both scans stay inside the partition for a total-preorder comparator, as
    // the module docs argue: the left scan stops at the parked pivot at the
    // latest (an element compares Equal against itself) and the right scan stops
    // at slot 0 at the latest (the median of three left the smallest of the
    // three there, and no swap reaches slot 0 because a swap needs
    // `left < right` with `left >= 1`). The indexing below is therefore in
    // bounds by construction, which is the one thing this port drops the
    // scripting port's `SortFailure` for.
    while left < right {
        // C#'s `keys[++left]`: the index moves before the compare. `left` only
        // grows from zero, so it stays non-negative here.
        loop {
            left += 1;
            if compare(&keys[left as usize], &keys[pivot_at]) != Ordering::Less {
                break;
            }
        }
        loop {
            right -= 1;
            if compare(&keys[pivot_at], &keys[right as usize]) != Ordering::Less {
                break;
            }
        }
        if left >= right {
            break;
        }
        keys.swap(left as usize, right as usize);
    }

    // Put the pivot in its right location.
    if left != pivot_at as isize {
        keys.swap(left as usize, pivot_at);
    }
    left as usize
}

/// `HeapSort`, the fallback when a partition runs its depth limit out.
fn heap_sort<T, F>(keys: &mut [T], compare: &mut F)
where
    T: Clone,
    F: FnMut(&T, &T) -> Ordering,
{
    let n = keys.len();
    for i in (1..=(n >> 1)).rev() {
        down_heap(keys, i, n, compare);
    }
    let mut i = n;
    while i > 1 {
        keys.swap(0, i - 1);
        down_heap(keys, 1, i - 1, compare);
        i -= 1;
    }
}

/// `DownHeap`: sift the element at the one-based `i` down through the first `n`.
fn down_heap<T, F>(keys: &mut [T], i: usize, n: usize, compare: &mut F)
where
    T: Clone,
    F: FnMut(&T, &T) -> Ordering,
{
    let d = keys[i - 1].clone();
    let mut i = i;
    while i <= n >> 1 {
        let mut child = 2 * i;
        if child < n && compare(&keys[child - 1], &keys[child]) == Ordering::Less {
            child += 1;
        }
        if compare(&d, &keys[child - 1]) != Ordering::Less {
            break;
        }
        keys[i - 1] = keys[child - 1].clone();
        i = child;
    }
    keys[i - 1] = d;
}

/// `InsertionSort`: the small-partition path, and the only sort a partition of
/// sixteen chunks or fewer ever sees.
fn insertion_sort<T, F>(keys: &mut [T], compare: &mut F)
where
    T: Clone,
    F: FnMut(&T, &T) -> Ordering,
{
    // The C# loop runs `i < keys.Length - 1`; the caller only reaches this with
    // four elements or more, and the guard keeps a zero-length partition from
    // subtracting one.
    if keys.len() < 2 {
        return;
    }
    for i in 0..keys.len() - 1 {
        let t = keys[i + 1].clone();
        let mut j = i as isize;
        while j >= 0 && compare(&t, &keys[j as usize]) == Ordering::Less {
            // `j + 1` is integer arithmetic in the C# too (`ArraySortHelper.cs`
            // 267), and it reaches 0 when the walk runs off the front of the
            // partition. The index is added before it is converted for the same
            // reason: `j` is an `isize` here, `-1 as usize + 1` overflows and
            // `(-1i64 + 1) as usize` is the slot the C# writes.
            keys[(j + 1) as usize] = keys[j as usize].clone();
            j -= 1;
        }
        keys[(j + 1) as usize] = t;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The elements of `v` in sorted order, so two slices compare as multisets.
    fn sorted_copy<T: Ord + Clone>(v: &[T]) -> Vec<T> {
        let mut w = v.to_vec();
        w.sort();
        w
    }

    /// A zero or one element slice is returned without a single comparison,
    /// which is `IntrospectiveSort`'s `Length > 1`.
    #[test]
    fn a_short_slice_is_never_compared() {
        let mut empty: Vec<usize> = Vec::new();
        sort(&mut empty, |_, _| Ordering::Equal);
        assert!(empty.is_empty());

        let mut one = vec![7usize];
        let mut compared = 0;
        sort(&mut one, |_, _| {
            compared += 1;
            Ordering::Equal
        });
        assert_eq!(compared, 0, "one element is sorted without a comparison");
        assert_eq!(one, vec![7]);
    }

    /// Two elements take the `partitionSize == 2` ladder: one comparison, in
    /// the C#'s own order of arguments.
    #[test]
    fn two_elements_take_the_pair_ladder() {
        let mut seen: Vec<(usize, usize)> = Vec::new();
        let mut keys = vec![5usize, 2];
        sort(&mut keys, |a, b| {
            seen.push((*a, *b));
            a.cmp(b)
        });
        assert_eq!(keys, vec![2, 5]);
        assert_eq!(seen, vec![(5, 2)], "exactly one comparison");
    }

    /// Three elements take the three-comparison ladder, and the order the three
    /// `SwapIfGreater` calls happen in is part of the port.
    #[test]
    fn three_elements_take_the_triple_ladder() {
        let mut seen: Vec<(usize, usize)> = Vec::new();
        let mut keys = vec![3usize, 1, 2];
        sort(&mut keys, |a, b| {
            seen.push((*a, *b));
            a.cmp(b)
        });
        assert_eq!(keys, vec![1, 2, 3]);
        assert_eq!(
            seen,
            vec![(3, 1), (1, 2), (3, 2)],
            "the ladder is (0,1) then (0,2) then (1,2), each call reading the \
             slots the one before it left"
        );
    }

    /// Sixteen elements stop at insertion sort and seventeen take a pivot, so
    /// the comparison count tells the two paths apart.
    #[test]
    fn the_threshold_is_sixteen() {
        let mut counts = [0usize; 2];
        for (slot, length) in [INTROSORT_SIZE_THRESHOLD, INTROSORT_SIZE_THRESHOLD + 1]
            .into_iter()
            .enumerate()
        {
            let mut keys: Vec<usize> = (0..length).rev().collect();
            sort(&mut keys, |a, b| {
                counts[slot] += 1;
                a.cmp(b)
            });
        }
        assert_eq!(
            counts[0],
            16 * 15 / 2,
            "sixteen reversed elements compare every pair once, the insertion \
             sort count"
        );
        assert!(
            counts[1] < 17 * 16 / 2,
            "seventeen reversed elements take far fewer than the insertion \
             sort count: {}",
            counts[1]
        );
    }

    /// The sort answers the sorted order on every input the battery walks, and
    /// it loses no element: the multiset before and after is the same.
    #[test]
    fn the_sort_is_a_sort() {
        let mut rng = 0x2545_F491_4F6C_DD1Du64;
        for length in [0usize, 1, 2, 3, 4, 15, 16, 17, 31, 32, 33, 64, 257] {
            for round in 0..8 {
                let mut keys: Vec<u32> = (0..length as u32).collect();
                // A xorshift shuffle, so the battery is deterministic and not
                // the already-sorted or reversed input every time.
                for i in (1..keys.len()).rev() {
                    rng ^= rng << 13;
                    rng ^= rng >> 7;
                    rng ^= rng << 17;
                    let j = (rng % (i as u64 + 1)) as usize;
                    keys.swap(i, j);
                }
                if round % 2 == 0 {
                    keys.reverse();
                }
                // Duplicates everywhere, because equal keys are the interesting
                // case for an unstable sort.
                for key in keys.iter_mut() {
                    *key %= 5;
                }
                let before = sorted_copy(&keys);
                sort(&mut keys, |a, b| a.cmp(b));
                assert_eq!(keys, before, "length {length} round {round}");
            }
        }
    }

    /// A pattern the C# battery names as an anti-quicksort input still answers
    /// the sorted order. It does not reach the depth limit, so this test does not
    /// pin the fallback: over it, over the length battery above and over the
    /// 65,536-entry lookup table, `heap_sort` is entered zero times and the limit
    /// is never exhausted. The fallback is reachable and the test below
    /// reaches it — the sibling port's depth-exhausting input drives it here
    /// at the same 534 comparisons and arrangement; `docs/found/Q731.md`
    /// records both measurements.
    #[test]
    fn a_six_hundred_element_pattern_answers_the_sorted_order() {
        // A long interleaved pattern: the recursion walks the partitions down
        // and every path answers the sorted order.
        let mut keys: Vec<u32> = Vec::new();
        for i in 0..600u32 {
            keys.push(if i % 2 == 0 { i } else { 600 - i });
        }
        let before = sorted_copy(&keys);
        sort(&mut keys, |a, b| a.cmp(b));
        assert_eq!(keys, before);
    }

    /// The depth-limit fallback, reached through [`sort`] and not by calling
    /// [`heap_sort`] directly: the sibling port's depth-exhausting input — the
    /// 48-element, twelve-level median-of-three killer — with the runtime's own
    /// answer to it. This file's other inputs never reach the fallback (the
    /// measurement in `docs/found/Q731.md` counts zero entries into it across
    /// the 600-element pattern, the length battery and the 65,536-entry
    /// lookup table), so this test is the one that reddens if the
    /// `depth_limit == 0` branch or the ported heapsort loop bounds are wrong.
    ///
    /// The input is the sibling's, built from the algorithm's own constants
    /// exactly as `ferroan_scripting`'s `functions::dotnet_sort` test of the
    /// same name builds it: at level `k` the partition is `[2k, n-1]`, index
    /// `2k` holds its smallest value and the middle index its second
    /// smallest, so the three sample swaps never fire, the pivot lands at the
    /// partition's front and the tail loses two elements per depth unit until
    /// the limit runs out while the partition is still above the threshold.
    ///
    /// The two literals are the sibling's and the runtime's. Sorting these
    /// same 48 elements on the .NET 10.0.15 runtime makes 534 comparisons and
    /// leaves the id arrangement asserted below — the probe is written out in
    /// `docs/found/Q357.md` under the twenty-third review pass — and the
    /// merge-round instrumented copy of this file measured the fallback
    /// entered once and `down_heap` 35 times on this input, answering the
    /// same 534 and the same arrangement, over `u32` keys and over `f32` keys
    /// alike (`docs/found/Q731.md`). The count is what tells the two paths
    /// apart when the keys tie, and so is the arrangement: a partition that
    /// stopped going to heap sort at the limit answers differently on both,
    /// which is the mutation this test exists to fail — dropping the
    /// `depth_limit == 0` branch reddens this test alone.
    #[test]
    fn a_partition_that_outruns_its_depth_goes_to_heap_sort() {
        const N: usize = 48;
        let levels = depth_limit(N) as usize;
        assert_eq!(levels, 12, "48 elements carry a depth limit of 2 * (5 + 1)");
        // Every unplaced slot takes one value above every placed one, so the
        // smallest and the second smallest of each partition stay unique and
        // the ties are among the elements the two paths move differently.
        let mut keys: Vec<(u32, usize)> = (0..N).map(|i| ((2 * levels) as u32, i)).collect();
        for k in 0..levels {
            let lo = 2 * k;
            let mid = lo + ((N - lo - 1) >> 1);
            keys[lo] = (lo as u32, lo);
            keys[mid] = ((lo + 1) as u32, mid);
        }

        let mut sorted = keys.clone();
        let mut compared = 0usize;
        sort(&mut sorted, |a, b| {
            compared += 1;
            a.0.cmp(&b.0)
        });

        assert_eq!(compared, 534, "the runtime makes this many comparisons");
        let ids: Vec<usize> = sorted.iter().map(|e| e.1).collect();
        assert_eq!(
            ids,
            [
                0usize, 23, 2, 24, 4, 25, 6, 26, 8, 27, 10, 28, 12, 29, 14, 30, 16, 31, 18, 32, 20,
                33, 22, 34, 3, 5, 7, 9, 11, 13, 15, 17, 19, 21, 35, 36, 37, 38, 39, 40, 41, 42, 43,
                44, 45, 46, 47, 1,
            ],
            "the runtime's arrangement of the tied elements"
        );
        // The keys are sorted, which the count and the order above already
        // imply and which states the property the row is about in one line.
        assert!(
            sorted.windows(2).all(|w| w[0].0 <= w[1].0),
            "the keys are sorted"
        );
    }
}

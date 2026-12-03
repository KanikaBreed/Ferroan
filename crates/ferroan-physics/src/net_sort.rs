// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// The MIT License (MIT)
//
// Copyright (c) .NET Foundation and Contributors
//
// All rights reserved.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
//
// Ported from src/runtime/src/libraries/System.Private.CoreLib/src/System/Collections/Generic/ArraySortHelper.cs
//   dotnet/dotnet @ 0427b9abbead3fa64c6655eb4290c537397131fa (.NET 10.0.14).
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `Span<T>.Sort(Comparison<T>)`: .NET's comparison introsort. It is not
//! stable. `RayCastBounded` sorts the kept hits by fraction with it
//! (`JoltPhysicsBackend.RayCasts.cs` 323–325 and 365–366), so the order of
//! equal fractions, and with it the hit a camera ray reports, follows these
//! swaps and not the collector's order.

use std::cmp::Ordering;

/// `ArraySortHelper<T>.IntrospectiveSort(Span<T>, Comparison<T>)`.
pub(crate) fn sort<T: Copy>(keys: &mut [T], compare: impl Fn(&T, &T) -> Ordering) {
    if keys.len() > 1 {
        intro_sort(keys, 2 * (keys.len().ilog2() + 1), &compare);
    }
}

/// `float.CompareTo(float)`: NaN sorts first and equals NaN, and the two
/// zeros are equal.
pub(crate) fn float_compare_to(a: f32, b: f32) -> Ordering {
    if a < b {
        Ordering::Less
    } else if a > b {
        Ordering::Greater
    } else if a == b {
        Ordering::Equal
    } else if a.is_nan() {
        if b.is_nan() {
            Ordering::Equal
        } else {
            Ordering::Less
        }
    } else {
        Ordering::Greater
    }
}

fn swap_if_greater<T>(keys: &mut [T], i: usize, j: usize, compare: &impl Fn(&T, &T) -> Ordering) {
    if compare(&keys[i], &keys[j]) == Ordering::Greater {
        keys.swap(i, j);
    }
}

fn intro_sort<T: Copy>(mut keys: &mut [T], mut depth: u32, compare: &impl Fn(&T, &T) -> Ordering) {
    while keys.len() > 1 {
        match keys.len() {
            2 => {
                swap_if_greater(keys, 0, 1, compare);
                return;
            }
            3 => {
                swap_if_greater(keys, 0, 1, compare);
                swap_if_greater(keys, 0, 2, compare);
                swap_if_greater(keys, 1, 2, compare);
                return;
            }
            4..=16 => {
                insertion_sort(keys, compare);
                return;
            }
            _ if depth == 0 => {
                heap_sort(keys, compare);
                return;
            }
            _ => {
                depth -= 1;
                let pivot = partition(keys, compare);
                intro_sort(&mut keys[pivot + 1..], depth, compare);
                keys = &mut keys[..pivot];
            }
        }
    }
}

fn insertion_sort<T: Copy>(keys: &mut [T], compare: &impl Fn(&T, &T) -> Ordering) {
    for i in 1..keys.len() {
        let key = keys[i];
        let mut j = i;
        while j > 0 && compare(&key, &keys[j - 1]) == Ordering::Less {
            keys[j] = keys[j - 1];
            j -= 1;
        }
        keys[j] = key;
    }
}

/// `PickPivotAndPartition`. The caller passes more than 16 keys.
fn partition<T: Copy>(keys: &mut [T], compare: &impl Fn(&T, &T) -> Ordering) -> usize {
    let high = keys.len() - 1;
    let middle = high >> 1;
    swap_if_greater(keys, 0, middle, compare);
    swap_if_greater(keys, 0, high, compare);
    swap_if_greater(keys, middle, high, compare);

    let pivot = keys[middle];
    keys.swap(middle, high - 1);
    let mut left = 0;
    let mut right = high - 1;
    // The sorted endpoints and the parked pivot stop both scans.
    while left < right {
        left += 1;
        while compare(&keys[left], &pivot) == Ordering::Less {
            left += 1;
        }
        right -= 1;
        while compare(&pivot, &keys[right]) == Ordering::Less {
            right -= 1;
        }
        if left >= right {
            break;
        }
        keys.swap(left, right);
    }
    if left != high - 1 {
        keys.swap(left, high - 1);
    }
    left
}

fn heap_sort<T: Copy>(keys: &mut [T], compare: &impl Fn(&T, &T) -> Ordering) {
    let len = keys.len();
    for root in (1..=len / 2).rev() {
        down_heap(keys, root, compare);
    }
    for end in (1..len).rev() {
        keys.swap(0, end);
        down_heap(&mut keys[..end], 1, compare);
    }
}

// The heap uses one-based positions, as in `ArraySortHelper.DownHeap`.
fn down_heap<T: Copy>(keys: &mut [T], mut root: usize, compare: &impl Fn(&T, &T) -> Ordering) {
    let key = keys[root - 1];
    while root <= keys.len() / 2 {
        let mut child = 2 * root;
        if child < keys.len() && compare(&keys[child - 1], &keys[child]) == Ordering::Less {
            child += 1;
        }
        if compare(&key, &keys[child - 1]) != Ordering::Less {
            break;
        }
        keys[root - 1] = keys[child - 1];
        root = child;
    }
    keys[root - 1] = key;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Equal keys tagged by their start index. .NET moves equal keys during
    /// partitioning, so a run of more than 16 equal keys is not left in order.
    #[test]
    fn equal_keys_follow_the_partition_swaps() {
        let mut keys: Vec<(f32, usize)> = (0..32).map(|i| (1.0, i)).collect();
        sort(&mut keys, |a, b| float_compare_to(a.0, b.0));
        assert!(keys.iter().all(|key| key.0 == 1.0));
        assert!(
            keys.iter().enumerate().any(|(i, key)| key.1 != i),
            "a stable sort would keep the start order"
        );
        let mut short: Vec<(f32, usize)> = (0..16).map(|i| (1.0, i)).collect();
        sort(&mut short, |a, b| float_compare_to(a.0, b.0));
        assert!(short.iter().enumerate().all(|(i, key)| key.1 == i));
    }

    #[test]
    fn floats_compare_as_dotnet_does() {
        assert_eq!(float_compare_to(f32::NAN, 0.0), Ordering::Less);
        assert_eq!(float_compare_to(0.0, f32::NAN), Ordering::Greater);
        assert_eq!(float_compare_to(f32::NAN, f32::NAN), Ordering::Equal);
        assert_eq!(float_compare_to(-0.0, 0.0), Ordering::Equal);
        let mut keys = [3.0_f32, -1.0, 2.0, 0.5, 9.0];
        sort(&mut keys, |a, b| float_compare_to(*a, *b));
        assert_eq!(keys, [-1.0, 0.5, 2.0, 3.0, 9.0]);
    }

    /// Pin9 `SortByFraction` on the pinned .NET, recorded by the file oracle:
    /// 32 kept hits, body `i` at index `i`, with tied fractions.
    #[test]
    fn kept_hits_sort_as_pin9_sorts_them() {
        let text = include_str!("../../../fixtures/jolt-file/camera/rays.txt");
        let field = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key))
                .expect(key)
        };
        let fractions: Vec<f32> = field("sort_in ")
            .split(' ')
            .map(|bits| f32::from_bits(u32::from_str_radix(bits, 16).expect("bits")))
            .collect();
        let want: Vec<usize> = field("sort_out ")
            .split(' ')
            .map(|body| body.parse().expect("body"))
            .collect();
        assert_eq!(fractions.len(), 32);
        let mut kept: Vec<(f32, usize)> = fractions.into_iter().zip(0..).collect();
        sort(&mut kept, |a, b| float_compare_to(a.0, b.0));
        let got: Vec<usize> = kept.iter().map(|hit| hit.1).collect();
        assert_eq!(got, want);
        let mut stable: Vec<usize> = (0..32).collect();
        stable.sort_by(|&a, &b| float_compare_to(kept_fraction(&kept, a), kept_fraction(&kept, b)));
        assert_ne!(stable, want, "the recorded case must tell the sorts apart");
    }

    fn kept_fraction(kept: &[(f32, usize)], body: usize) -> f32 {
        kept.iter()
            .find(|hit| hit.1 == body)
            .map_or(f32::NAN, |hit| hit.0)
    }
}

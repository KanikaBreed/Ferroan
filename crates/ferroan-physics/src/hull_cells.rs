// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/PrimHullCells.cs
//   (Build 123-162, CoarserCandidates and CandidateCellCounts 186-219,
//   SplitProfile 253-333, PathSplits 358-388, CellPoints 393-413,
//   the result fields 426-433)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! Candidate sectors and spans for one physical prim.
//!
//! A cell is one convex piece of the profile swept across one span of the
//! path. The fine split is 30 degrees of profile and 30 degrees of path.
//! When that product is past [`MAX_CELLS`], the profile is coarsened and the
//! finest path that still fits is kept. Asking to materialise a split past
//! the cap reports `physics.prim-cells` and returns nothing. Which candidate
//! cooks, and whether the hole stays open, is P3.71.

use std::collections::HashSet;

use ferroan_diag::{Kind, PHYSICS_PRIM_CELLS, refuse};

use crate::prim_rings::PrimRings;

/// The most cells one prim is split into. `PrimHullCells.MaxCells`.
pub const MAX_CELLS: usize = 64;

const FINE_SECTOR_DEGREES: f64 = 30.0;
const FINE_SPAN_DEGREES: f64 = 30.0;
const SECTOR_LADDER: [f64; 7] = [30.0, 45.0, 60.0, 90.0, 120.0, 180.0, 360.0];
const SPAN_LADDER: [f64; 10] = [
    15.0, 30.0, 45.0, 60.0, 90.0, 120.0, 180.0, 360.0, 720.0, 1440.0,
];
const ANGLE_TOLERANCE: f64 = 1e-3;
const DEGREES: f64 = 180.0 / std::f64::consts::PI;

/// A point on one ring: vertex `a`, or fraction `t` of the way to vertex `b`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RingPoint {
    /// Index of the first vertex in the layer.
    pub a: i32,
    /// Index of the second vertex. Equal to `a` when the point is a vertex.
    pub b: i32,
    /// Fraction from `a` to `b`. Zero when the point is a vertex.
    pub t: f32,
}

/// One sector of the profile and one span of the path.
#[derive(Clone, Debug, PartialEq)]
pub struct CellCandidate {
    /// Profile sector, in degrees.
    pub sector_degrees: f64,
    /// Path span, in degrees.
    pub span_degrees: f64,
    /// Convex pieces of the profile. Each piece is a ring of points.
    pub pieces: Vec<Vec<RingPoint>>,
    /// Inclusive layer ranges, one per path span.
    pub spans: Vec<(i32, i32)>,
}

impl CellCandidate {
    /// Profile pieces times path spans.
    #[must_use]
    pub fn count(&self) -> usize {
        self.pieces.len().saturating_mul(self.spans.len())
    }
}

struct ProfileSplit {
    sector_degrees: f64,
    pieces: Vec<Vec<RingPoint>>,
    key: String,
}

struct PathSplit {
    span_degrees: f64,
    spans: Vec<(i32, i32)>,
    key: String,
}

struct Split {
    fine: CellCandidate,
    build: Vec<CellCandidate>,
    counts: Vec<usize>,
}

/// Cell counts `CandidateCellCounts` would cook, without cooking.
///
/// The fine split when it fits, otherwise the coarser pairs. Empty when the
/// rings are not a profile swept along a path.
#[must_use]
pub fn candidate_cell_counts(rings: &PrimRings) -> Vec<usize> {
    split(rings).map(|item| item.counts).unwrap_or_default()
}

/// The pairs `Build` would hand to the cooker, in that order.
///
/// The fine pair is first when it fits. No pair has more than [`MAX_CELLS`]
/// cells. Empty when the rings do not describe a swept profile.
#[must_use]
pub fn build_candidates(rings: &PrimRings) -> Vec<CellCandidate> {
    split(rings).map(|item| item.build).unwrap_or_default()
}

/// The 30 / 30 split, including when its cell count is past [`MAX_CELLS`].
#[must_use]
pub fn fine_candidate(rings: &PrimRings) -> Option<CellCandidate> {
    split(rings).map(|item| item.fine)
}

/// `CheckRings` (`PrimHullCells.cs` 224-235): what is wrong with the rings,
/// or `None` when they are a profile swept along a path. `Build` reads it
/// before any cook, and its text is the failure a refused set records.
#[must_use]
pub fn rings_problem(rings: &PrimRings) -> Option<&'static str> {
    check_rings(rings)
}

/// Points of each cell, in layer order, duplicates dropped.
///
/// `None` when the rings are unusable, a point index does not exist, or the
/// product is past `physics.prim-cells`. A product past the cap is refused
/// and is not returned in part.
#[must_use]
pub fn materialize_cells(
    rings: &PrimRings,
    candidate: &CellCandidate,
) -> Option<Vec<Vec<[f32; 3]>>> {
    let count = candidate.count();
    if count > MAX_CELLS {
        refuse(
            PHYSICS_PRIM_CELLS,
            Kind::Hard,
            MAX_CELLS as u64,
            u64::try_from(count).unwrap_or(u64::MAX),
            "physics.hull-cells",
        );
        return None;
    }
    if check_rings(rings).is_some() {
        return None;
    }
    cell_points(rings, candidate)
}

fn split(rings: &PrimRings) -> Option<Split> {
    if check_rings(rings).is_some() {
        return None;
    }
    let profiles = profile_splits(rings)?;
    let paths = path_splits(rings)?;
    let fine_profile = profiles
        .iter()
        .find(|profile| (profile.sector_degrees - FINE_SECTOR_DEGREES).abs() < 1.0e-9)?;
    let fine_path = finest_span(&paths)?;
    let fine = to_public(fine_profile, fine_path);
    let extras = coarser(&profiles, &paths, fine_profile, fine_path);
    let fine_count = fine.count();
    let fits = fine_count <= MAX_CELLS;
    let mut build = Vec::new();
    if fits {
        build.push(fine.clone());
    }
    build.extend(extras.iter().cloned());
    let counts = if fits {
        vec![fine_count]
    } else {
        extras.iter().map(CellCandidate::count).collect()
    };
    Some(Split {
        fine,
        build,
        counts,
    })
}

fn to_public(profile: &ProfileSplit, path: &PathSplit) -> CellCandidate {
    CellCandidate {
        sector_degrees: profile.sector_degrees,
        span_degrees: path.span_degrees,
        pieces: profile.pieces.clone(),
        spans: path.spans.clone(),
    }
}

fn coarser(
    profiles: &[ProfileSplit],
    paths: &[PathSplit],
    skip_profile: &ProfileSplit,
    skip_path: &PathSplit,
) -> Vec<CellCandidate> {
    let mut seen = HashSet::new();
    seen.insert(pair_key(&skip_profile.key, &skip_path.key));
    let mut out = Vec::new();
    for profile in profiles {
        for path in paths {
            if profile.pieces.len().saturating_mul(path.spans.len()) > MAX_CELLS {
                continue;
            }
            let key = pair_key(&profile.key, &path.key);
            if seen.insert(key) {
                out.push(to_public(profile, path));
            }
            // Paths run from the finest span to the coarsest. The first that
            // fits is the one this profile keeps.
            break;
        }
    }
    out
}

fn pair_key(profile: &str, path: &str) -> String {
    let mut key = String::with_capacity(profile.len() + path.len() + 1);
    key.push_str(profile);
    key.push('|');
    key.push_str(path);
    key
}

fn check_rings(rings: &PrimRings) -> Option<&'static str> {
    let centre = usize::from(rings.has_centre);
    let Some(layers) = usize::try_from(rings.layer_count).ok() else {
        return Some("the rings are not a profile swept along a path");
    };
    let Some(layer_vertex) = usize::try_from(rings.layer_vertex_count).ok() else {
        return Some("the rings are not a profile swept along a path");
    };
    let Some(outer) = usize::try_from(rings.outer_vertex_count).ok() else {
        return Some("the rings are not a profile swept along a path");
    };
    let Some(hollow) = usize::try_from(rings.hollow_vertex_count).ok() else {
        return Some("the rings are not a profile swept along a path");
    };
    let Some(ring) = centre
        .checked_add(outer)
        .and_then(|sum| sum.checked_add(hollow))
    else {
        return Some("the rings are not a profile swept along a path");
    };
    let Some(vertices) = layers.checked_mul(layer_vertex) else {
        return Some("the rings are not a profile swept along a path");
    };
    if layers < 2
        || outer < 2
        || layer_vertex != ring
        || rings.profile_angles.len() != layer_vertex
        || rings.layer_turns.len() != layers
        || rings.layer_twists.len() != layers
        || rings.vertices.len() != vertices
    {
        return Some("the rings are not a profile swept along a path");
    }
    None
}

fn profile_splits(rings: &PrimRings) -> Option<Vec<ProfileSplit>> {
    let mut splits = Vec::new();
    let mut keys = HashSet::new();
    for sector in SECTOR_LADDER {
        let split = split_profile(rings, sector)?;
        if keys.insert(split.key.clone()) || splits.is_empty() {
            splits.push(split);
        }
    }
    if splits.is_empty() {
        None
    } else {
        Some(splits)
    }
}

fn split_profile(rings: &PrimRings, sector_degrees: f64) -> Option<ProfileSplit> {
    let centre = usize::from(rings.has_centre);
    let outer_n = usize::try_from(rings.outer_vertex_count).ok()?;
    let hollow_n = usize::try_from(rings.hollow_vertex_count).ok()?;
    let mut outer = Vec::with_capacity(outer_n);
    for k in 0..outer_n {
        outer.push(f64::from(*rings.profile_angles.get(centre + k)?));
    }
    let sweep = *outer.last()?;
    let sector = sector_degrees / DEGREES;
    let pieces = if hollow_n > 0 {
        hollow_pieces(rings, centre, outer_n, hollow_n, &outer, sector)?
    } else if sweep >= 2.0 * std::f64::consts::PI - ANGLE_TOLERANCE {
        let count = usize::try_from(rings.layer_vertex_count).ok()?;
        let mut piece = Vec::with_capacity(count);
        for index in 0..count {
            let index = i32::try_from(index).ok()?;
            piece.push(RingPoint {
                a: index,
                b: index,
                t: 0.0,
            });
        }
        vec![piece]
    } else {
        cut_pieces(centre, &outer)?
    };
    let key = profile_key(&pieces);
    Some(ProfileSplit {
        sector_degrees,
        pieces,
        key,
    })
}

fn hollow_pieces(
    rings: &PrimRings,
    centre: usize,
    outer_n: usize,
    hollow_n: usize,
    outer: &[f64],
    sector: f64,
) -> Option<Vec<Vec<RingPoint>>> {
    let first = centre + outer_n;
    let mut hollow = Vec::with_capacity(hollow_n);
    for j in 0..hollow_n {
        let stored = first + hollow_n - 1 - j;
        hollow.push(f64::from(*rings.profile_angles.get(stored)?));
    }
    let mut merged = Vec::with_capacity(outer.len() + hollow.len());
    merged.extend_from_slice(outer);
    merged.extend_from_slice(&hollow);
    merged.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    let mut bounds = Vec::new();
    for value in merged {
        if bounds
            .last()
            .is_none_or(|last| value - *last > ANGLE_TOLERANCE)
        {
            bounds.push(value);
        }
    }
    let mut pieces = Vec::new();
    let mut start = 0usize;
    while start + 1 < bounds.len() {
        let mut end = start + 1;
        while end + 1 < bounds.len() && bounds[end + 1] - bounds[start] <= sector + ANGLE_TOLERANCE
        {
            end += 1;
        }
        let mut piece = Vec::new();
        for &angle in bounds.iter().take(end + 1).skip(start) {
            piece.push(point_at(
                outer,
                |slot| i32::try_from(centre + slot).ok(),
                angle,
            )?);
            piece.push(point_at(
                &hollow,
                |slot| i32::try_from(first + hollow_n - 1 - slot).ok(),
                angle,
            )?);
        }
        pieces.push(piece);
        start = end;
    }
    Some(pieces)
}

fn cut_pieces(centre: usize, outer: &[f64]) -> Option<Vec<Vec<RingPoint>>> {
    let limit = std::f64::consts::PI + ANGLE_TOLERANCE;
    let mut pieces = Vec::new();
    let mut start = 0usize;
    while start + 1 < outer.len() {
        let mut end = start + 1;
        while end + 1 < outer.len() && outer[end + 1] - outer[start] <= limit {
            end += 1;
        }
        let mut piece = Vec::new();
        if centre == 1 {
            piece.push(RingPoint { a: 0, b: 0, t: 0.0 });
        }
        for slot in start..=end {
            let index = i32::try_from(centre + slot).ok()?;
            piece.push(RingPoint {
                a: index,
                b: index,
                t: 0.0,
            });
        }
        pieces.push(piece);
        start = end;
    }
    Some(pieces)
}

fn point_at(
    angles: &[f64],
    layer_index: impl Fn(usize) -> Option<i32>,
    at: f64,
) -> Option<RingPoint> {
    let count = angles.len();
    if count == 0 {
        return None;
    }
    for (slot, angle) in angles.iter().enumerate() {
        if (angle - at).abs() < ANGLE_TOLERANCE {
            let index = layer_index(slot)?;
            return Some(RingPoint {
                a: index,
                b: index,
                t: 0.0,
            });
        }
    }
    for slot in 0..count - 1 {
        if at > angles[slot] && at < angles[slot + 1] {
            let t = ((at - angles[slot]) / (angles[slot + 1] - angles[slot])) as f32;
            return Some(RingPoint {
                a: layer_index(slot)?,
                b: layer_index(slot + 1)?,
                t,
            });
        }
    }
    let end = layer_index(if at <= angles[0] { 0 } else { count - 1 })?;
    Some(RingPoint {
        a: end,
        b: end,
        t: 0.0,
    })
}

fn profile_key(pieces: &[Vec<RingPoint>]) -> String {
    let mut key = String::new();
    for piece in pieces {
        for point in piece {
            key.push_str(&point.a.to_string());
            key.push(',');
            key.push_str(&point.b.to_string());
            key.push(',');
            key.push_str(&point.t.to_bits().to_string());
            key.push(' ');
        }
        key.push('/');
    }
    key
}

fn path_splits(rings: &PrimRings) -> Option<Vec<PathSplit>> {
    let layers = usize::try_from(rings.layer_count).ok()?;
    let intervals = layers - 1;
    let mut total = 0.0f64;
    for index in 0..intervals {
        let turn = (rings.layer_turns[index + 1] - rings.layer_turns[index]).abs();
        let twist = (rings.layer_twists[index + 1] - rings.layer_twists[index]).abs();
        total += f64::from(turn + twist) * DEGREES;
    }
    let per_interval = total / intervals as f64;
    let mut splits = Vec::new();
    let mut keys = HashSet::new();
    for span_degrees in SPAN_LADDER {
        let per = span_length(per_interval, span_degrees, intervals)?;
        if per == 0 {
            return None;
        }
        let count = intervals.div_ceil(per);
        let mut spans = Vec::with_capacity(count);
        let mut at = 0i32;
        for span_index in 0..count {
            let extra = usize::from(span_index < intervals % count);
            let length = intervals / count + extra;
            let last = at.checked_add(i32::try_from(length).ok()?)?;
            spans.push((at, last));
            at = last;
        }
        let key = path_key(&spans);
        let is_fine = (span_degrees - FINE_SPAN_DEGREES).abs() < 1.0e-9;
        if keys.insert(key.clone()) || is_fine {
            splits.push(PathSplit {
                span_degrees,
                spans,
                key,
            });
        }
    }
    if splits.is_empty() {
        None
    } else {
        Some(splits)
    }
}

fn span_length(per_interval: f64, span_degrees: f64, intervals: usize) -> Option<usize> {
    if per_interval < 1.0e-6 {
        return Some(intervals);
    }
    let floored = (span_degrees / per_interval + 1.0e-6).floor();
    let raw = floored as i32;
    let cap = i32::try_from(intervals).ok()?;
    usize::try_from(raw.clamp(1, cap)).ok()
}

fn path_key(spans: &[(i32, i32)]) -> String {
    let mut key = String::new();
    for (first, last) in spans {
        key.push_str(&first.to_string());
        key.push('-');
        key.push_str(&last.to_string());
        key.push(' ');
    }
    key
}

fn finest_span(paths: &[PathSplit]) -> Option<&PathSplit> {
    paths
        .iter()
        .find(|path| (path.span_degrees - FINE_SPAN_DEGREES).abs() < 1.0e-9)
}

fn cell_points(rings: &PrimRings, candidate: &CellCandidate) -> Option<Vec<Vec<[f32; 3]>>> {
    let mut cells = Vec::with_capacity(candidate.count());
    for piece in &candidate.pieces {
        for &(first, last) in &candidate.spans {
            if last < first {
                return None;
            }
            let mut seen = HashSet::new();
            let mut points = Vec::new();
            for layer in first..=last {
                for point in piece {
                    let value = interpolate(rings, layer, *point)?;
                    let bits = [canon(value[0]), canon(value[1]), canon(value[2])];
                    if seen.insert(bits) {
                        points.push(value);
                    }
                }
            }
            cells.push(points);
        }
    }
    Some(cells)
}

fn interpolate(rings: &PrimRings, layer: i32, point: RingPoint) -> Option<[f32; 3]> {
    let start = vertex_at(rings, layer, point.a)?;
    let end = vertex_at(rings, layer, point.b)?;
    Some([
        start[0] + (end[0] - start[0]) * point.t,
        start[1] + (end[1] - start[1]) * point.t,
        start[2] + (end[2] - start[2]) * point.t,
    ])
}

fn vertex_at(rings: &PrimRings, layer: i32, index: i32) -> Option<[f32; 3]> {
    let layer = usize::try_from(layer).ok()?;
    let index = usize::try_from(index).ok()?;
    let size = usize::try_from(rings.layer_vertex_count).ok()?;
    let offset = layer.checked_mul(size)?.checked_add(index)?;
    rings.vertices.get(offset).copied()
}

fn canon(value: f32) -> u32 {
    let bits = value.to_bits();
    if bits == 0x8000_0000 { 0 } else { bits }
}

#[cfg(test)]
mod tests {
    use super::{
        CellCandidate, MAX_CELLS, RingPoint, build_candidates, candidate_cell_counts,
        fine_candidate, materialize_cells,
    };
    use crate::prim_rings::{
        CircularPrim, PrimRings, StraightPrim, circular_rings, straight_rings,
    };

    #[test]
    fn cell_candidates_match_the_pinned_splits() {
        let _guard = limits_lock();
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/cells/candidates.txt");
        let text = std::fs::read_to_string(&path).expect("cell fixture");
        let (header, cases) = parse_fixture(&text);
        assert_eq!(header.max_cells, MAX_CELLS);
        assert_eq!(header.fine_sector, 30.0);
        assert_eq!(header.fine_span, 30.0);
        assert_eq!(cases.len(), 6);
        let mut fuzz = false;
        for case in &cases {
            if case.name == "invalid" {
                assert!(case.fine_count.is_none());
                assert!(!case.fits);
                assert!(case.counts.is_empty());
                assert_eq!(case.build, 0);
                let bad = bad_rings();
                assert!(candidate_cell_counts(&bad).is_empty());
                assert!(build_candidates(&bad).is_empty());
                assert!(fine_candidate(&bad).is_none());
                continue;
            }
            let rings = rings_for(case);
            let fine = fine_candidate(&rings).expect("fine");
            let fine_count = case.fine_count.expect("fine count");
            assert_eq!(fine.count(), fine_count);
            assert_eq!(fine.pieces.len(), case.fine_pieces);
            assert_eq!(fine.spans.len(), case.fine_spans);
            assert_eq!(fine.sector_degrees, case.fine_sector);
            assert_eq!(fine.span_degrees, case.fine_span);
            assert_eq!(fine.spans, case.fine_span_at);
            assert_eq!(
                piece_points(fine.pieces.first().expect("fine piece")),
                case.fine_ring
            );
            assert_eq!(fine_pieces_digest(&fine), case.fine_pieces_digest);
            assert_eq!(case.fits, fine_count <= MAX_CELLS);
            assert_eq!(candidate_cell_counts(&rings), case.counts);
            let build = build_candidates(&rings);
            assert_eq!(build.len(), case.build);
            assert_eq!(build.len(), case.candidates.len());
            for (got, want) in build.iter().zip(&case.candidates) {
                assert_eq!(got.sector_degrees, want.sector);
                assert_eq!(got.span_degrees, want.span);
                assert_eq!(got.pieces.len(), want.pieces);
                assert_eq!(got.spans.len(), want.spans);
                assert_eq!(got.count(), want.count);
                assert!(got.count() <= MAX_CELLS);
            }
            assert_eq!(build.first().expect("candidate").spans, case.spans);
            assert_eq!(
                piece_points(build[0].pieces.first().expect("piece")),
                case.ring
            );
            let cells = build
                .iter()
                .map(|candidate| materialize_cells(&rings, candidate).expect("cells"))
                .collect::<Vec<_>>();
            let first_cell = cells.first().and_then(|item| item.first()).expect("cell");
            assert_eq!(first_cell.len(), case.cell0_points);
            let first = first_cell.first().expect("point");
            assert_eq!(
                [first[0].to_bits(), first[1].to_bits(), first[2].to_bits()],
                case.first
            );
            assert_eq!(pieces_digest(&build), case.pieces_digest);
            assert_eq!(cells_digest(&cells), case.cells_digest);
            assert!(case.counts.iter().all(|count| *count <= MAX_CELLS));
            if !case.fits {
                assert!(fine_count > MAX_CELLS);
                assert!(build.iter().all(|candidate| {
                    candidate.sector_degrees != case.fine_sector
                        || candidate.span_degrees != case.fine_span
                }));
                let before = limit_hits();
                assert!(materialize_cells(&rings, &fine).is_none());
                assert!(limit_hits() > before);
                fuzz = true;
            }
        }
        assert!(fuzz);
    }

    fn bad_rings() -> PrimRings {
        PrimRings {
            layer_count: 1,
            layer_vertex_count: 2,
            has_centre: false,
            outer_vertex_count: 2,
            hollow_vertex_count: 0,
            profile_angles: vec![0.0, 1.0],
            layer_turns: vec![0.0],
            layer_twists: vec![0.0],
            vertices: vec![[0.0; 3], [0.0; 3]],
            faces: Vec::new(),
        }
    }

    fn rings_for(case: &Case) -> PrimRings {
        let size = [
            f32::from_bits(case.size[0]),
            f32::from_bits(case.size[1]),
            f32::from_bits(case.size[2]),
        ];
        let lod = case.lod as f32;
        if case.path_curve == 32 || case.path_curve == 48 {
            circular_rings(&CircularPrim {
                profile_begin: case.profile_begin,
                profile_end: case.profile_end,
                path_begin: case.path_begin,
                path_end: case.path_end,
                profile_curve: case.profile_curve,
                path_curve: case.path_curve,
                path_scale_x: case.path_scale_x,
                path_scale_y: case.path_scale_y,
                path_shear_x: 0,
                path_shear_y: 0,
                path_twist: 0,
                path_twist_begin: 0,
                path_taper_x: 0,
                path_taper_y: 0,
                path_skew: 0,
                path_radius_offset: 0,
                path_revolutions: 0,
                profile_hollow: case.hollow,
                size,
                lod,
            })
            .expect("circular rings")
        } else {
            straight_rings(&StraightPrim {
                profile_begin: case.profile_begin,
                profile_end: case.profile_end,
                path_begin: case.path_begin,
                path_end: case.path_end,
                profile_curve: case.profile_curve,
                path_curve: case.path_curve,
                profile_hollow: case.hollow,
                path_scale_x: case.path_scale_x,
                path_scale_y: case.path_scale_y,
                path_shear_x: 0,
                path_shear_y: 0,
                path_twist: 0,
                path_twist_begin: 0,
                size,
                lod,
            })
            .expect("straight rings")
        }
    }

    fn piece_points(piece: &[RingPoint]) -> Vec<(i32, i32, u32)> {
        piece
            .iter()
            .map(|point| (point.a, point.b, point.t.to_bits()))
            .collect()
    }

    fn fine_pieces_digest(candidate: &CellCandidate) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        put_i32(&mut hasher, candidate.pieces.len());
        for piece in &candidate.pieces {
            put_i32(&mut hasher, piece.len());
            for point in piece {
                hasher.update(point.a.to_le_bytes());
                hasher.update(point.b.to_le_bytes());
                hasher.update(point.t.to_le_bytes());
            }
        }
        format!("{:X}", hasher.finalize())
    }

    fn pieces_digest(candidates: &[CellCandidate]) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        for candidate in candidates {
            put_i32(&mut hasher, candidate.pieces.len());
            for piece in &candidate.pieces {
                put_i32(&mut hasher, piece.len());
                for point in piece {
                    hasher.update(point.a.to_le_bytes());
                    hasher.update(point.b.to_le_bytes());
                    hasher.update(point.t.to_le_bytes());
                }
            }
            put_i32(&mut hasher, candidate.spans.len());
            for (first, last) in &candidate.spans {
                hasher.update(first.to_le_bytes());
                hasher.update(last.to_le_bytes());
            }
        }
        format!("{:X}", hasher.finalize())
    }

    fn cells_digest(candidates: &[Vec<Vec<[f32; 3]>>]) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        for cells in candidates {
            put_i32(&mut hasher, cells.len());
            for cell in cells {
                put_i32(&mut hasher, cell.len());
                for point in cell {
                    for value in point {
                        hasher.update(value.to_le_bytes());
                    }
                }
            }
        }
        format!("{:X}", hasher.finalize())
    }

    fn put_i32(hasher: &mut impl sha2::Digest, value: usize) {
        let value = i32::try_from(value).expect("len");
        hasher.update(value.to_le_bytes());
    }

    struct Header {
        max_cells: usize,
        fine_sector: f64,
        fine_span: f64,
    }

    struct Want {
        sector: f64,
        span: f64,
        pieces: usize,
        spans: usize,
        count: usize,
    }

    struct Case {
        name: String,
        profile_curve: u8,
        profile_begin: u16,
        profile_end: u16,
        path_begin: u16,
        path_end: u16,
        path_curve: u8,
        path_scale_x: u8,
        path_scale_y: u8,
        hollow: u16,
        size: [u32; 3],
        lod: u32,
        fine_count: Option<usize>,
        fine_pieces: usize,
        fine_spans: usize,
        fine_sector: f64,
        fine_span: f64,
        fits: bool,
        counts: Vec<usize>,
        build: usize,
        candidates: Vec<Want>,
        spans: Vec<(i32, i32)>,
        ring: Vec<(i32, i32, u32)>,
        fine_span_at: Vec<(i32, i32)>,
        fine_ring: Vec<(i32, i32, u32)>,
        fine_pieces_digest: String,
        cell0_points: usize,
        first: [u32; 3],
        pieces_digest: String,
        cells_digest: String,
    }

    fn parse_fixture(text: &str) -> (Header, Vec<Case>) {
        assert!(text.starts_with("format 1\n"));
        assert!(text.contains("method CandidateCellCounts\n"));
        assert!(text.contains("source PrimHullCells.cs 123-162\n"));
        assert!(text.contains("source_coarser PrimHullCells.cs 186-219\n"));
        assert!(text.contains("source_profile PrimHullCells.cs 253-333\n"));
        assert!(text.contains("source_path PrimHullCells.cs 358-388\n"));
        assert!(text.contains("source_points PrimHullCells.cs 393-413\n"));
        assert!(text.contains("source_fields PrimHullCells.cs 426-433\n"));
        assert!(text.contains("byte_order little-endian\n"));
        let mut header = Header {
            max_cells: 0,
            fine_sector: 0.0,
            fine_span: 0.0,
        };
        let mut cases = Vec::new();
        let mut current: Option<Case> = None;
        for line in text.lines() {
            if let Some(name) = line.strip_prefix("case ") {
                if let Some(done) = current.take() {
                    cases.push(done);
                }
                current = Some(empty_case(name));
                continue;
            }
            if let Some(case) = current.as_mut() {
                fill_case(case, line);
            } else {
                fill_header(&mut header, line);
            }
        }
        if let Some(done) = current {
            cases.push(done);
        }
        let declared = text
            .lines()
            .find_map(|line| line.strip_prefix("cases "))
            .expect("cases")
            .parse::<usize>()
            .expect("cases");
        assert_eq!(declared, cases.len());
        (header, cases)
    }

    fn empty_case(name: &str) -> Case {
        Case {
            name: name.to_owned(),
            profile_curve: 0,
            profile_begin: 0,
            profile_end: 0,
            path_begin: 0,
            path_end: 0,
            path_curve: 0,
            path_scale_x: 0,
            path_scale_y: 0,
            hollow: 0,
            size: [0; 3],
            lod: 0,
            fine_count: None,
            fine_pieces: 0,
            fine_spans: 0,
            fine_sector: 0.0,
            fine_span: 0.0,
            fits: false,
            counts: Vec::new(),
            build: 0,
            candidates: Vec::new(),
            spans: Vec::new(),
            ring: Vec::new(),
            fine_span_at: Vec::new(),
            fine_ring: Vec::new(),
            fine_pieces_digest: String::new(),
            cell0_points: 0,
            first: [0; 3],
            pieces_digest: String::new(),
            cells_digest: String::new(),
        }
    }

    fn fill_header(header: &mut Header, line: &str) {
        if let Some(value) = line.strip_prefix("max_cells ") {
            header.max_cells = value.parse().expect("max");
        } else if let Some(value) = line.strip_prefix("fine_sector ") {
            header.fine_sector = value.parse().expect("sector");
        } else if let Some(value) = line.strip_prefix("fine_span ") {
            header.fine_span = value.parse().expect("span");
        }
    }

    fn fill_case(case: &mut Case, line: &str) {
        if let Some(value) = line.strip_prefix("profile_curve ") {
            case.profile_curve = value.parse().expect("profile");
        } else if let Some(value) = line.strip_prefix("profile_begin ") {
            case.profile_begin = value.parse().expect("begin");
        } else if let Some(value) = line.strip_prefix("profile_end ") {
            case.profile_end = value.parse().expect("end");
        } else if let Some(value) = line.strip_prefix("path_begin ") {
            case.path_begin = value.parse().expect("path begin");
        } else if let Some(value) = line.strip_prefix("path_end ") {
            case.path_end = value.parse().expect("path end");
        } else if let Some(value) = line.strip_prefix("path_curve ") {
            case.path_curve = value.parse().expect("path");
        } else if let Some(value) = line.strip_prefix("path_scale_x ") {
            case.path_scale_x = value.parse().expect("scale x");
        } else if let Some(value) = line.strip_prefix("path_scale_y ") {
            case.path_scale_y = value.parse().expect("scale y");
        } else if let Some(value) = line.strip_prefix("hollow ") {
            case.hollow = value.parse().expect("hollow");
        } else if let Some(value) = line.strip_prefix("size ") {
            let mut parts = value.split(' ');
            case.size = [
                hex_u32(parts.next().expect("x")),
                hex_u32(parts.next().expect("y")),
                hex_u32(parts.next().expect("z")),
            ];
            assert!(parts.next().is_none());
        } else if let Some(value) = line.strip_prefix("lod ") {
            case.lod = value.parse().expect("lod");
        } else if let Some(value) = line.strip_prefix("fine_count ") {
            case.fine_count = if value == "none" {
                None
            } else {
                Some(value.parse().expect("fine count"))
            };
        } else if let Some(value) = line.strip_prefix("fine_pieces ") {
            case.fine_pieces = value.parse().expect("fine pieces");
        } else if let Some(value) = line.strip_prefix("fine_spans ") {
            case.fine_spans = value.parse().expect("fine spans");
        } else if let Some(value) = line.strip_prefix("fine_sector ") {
            case.fine_sector = value.parse().expect("fine sector");
        } else if let Some(value) = line.strip_prefix("fine_span ") {
            case.fine_span = value.parse().expect("fine span");
        } else if let Some(value) = line.strip_prefix("fits ") {
            case.fits = value == "true";
        } else if let Some(value) = line.strip_prefix("counts") {
            case.counts = value
                .split_whitespace()
                .map(|item| item.parse().expect("count"))
                .collect();
        } else if let Some(value) = line.strip_prefix("build ") {
            case.build = value.parse().expect("build");
        } else if let Some(value) = line.strip_prefix("candidate ") {
            case.candidates.push(parse_candidate(value));
        } else if let Some(value) = line.strip_prefix("fine_span_at") {
            case.fine_span_at = parse_spans(value);
        } else if let Some(value) = line.strip_prefix("spans") {
            case.spans = parse_spans(value);
        } else if let Some(value) = line.strip_prefix("fine_ring") {
            case.fine_ring = parse_ring(value);
        } else if let Some(value) = line.strip_prefix("ring") {
            case.ring = parse_ring(value);
        } else if let Some(value) = line.strip_prefix("fine_pieces_digest ") {
            case.fine_pieces_digest = value.to_owned();
        } else if let Some(value) = line.strip_prefix("cell0_points ") {
            case.cell0_points = value.parse().expect("points");
        } else if let Some(value) = line.strip_prefix("first ") {
            let mut parts = value.split(' ');
            case.first = [
                hex_u32(parts.next().expect("x")),
                hex_u32(parts.next().expect("y")),
                hex_u32(parts.next().expect("z")),
            ];
            assert!(parts.next().is_none());
        } else if let Some(value) = line.strip_prefix("pieces_digest ") {
            case.pieces_digest = value.to_owned();
        } else if let Some(value) = line.strip_prefix("cells_digest ") {
            case.cells_digest = value.to_owned();
        }
    }

    fn parse_candidate(value: &str) -> Want {
        let mut parts = value.split(' ');
        let _index = parts.next().expect("index");
        assert_eq!(parts.next(), Some("sector"));
        let sector = parts.next().expect("sector").parse().expect("sector");
        assert_eq!(parts.next(), Some("span"));
        let span = parts.next().expect("span").parse().expect("span");
        assert_eq!(parts.next(), Some("pieces"));
        let pieces = parts.next().expect("pieces").parse().expect("pieces");
        assert_eq!(parts.next(), Some("spans"));
        let spans = parts.next().expect("spans").parse().expect("spans");
        assert_eq!(parts.next(), Some("count"));
        let count = parts.next().expect("count").parse().expect("count");
        assert!(parts.next().is_none());
        Want {
            sector,
            span,
            pieces,
            spans,
            count,
        }
    }

    fn parse_spans(value: &str) -> Vec<(i32, i32)> {
        value
            .split_whitespace()
            .map(|item| {
                let (first, last) = item.split_once('-').expect("span");
                (first.parse().expect("first"), last.parse().expect("last"))
            })
            .collect()
    }

    fn parse_ring(value: &str) -> Vec<(i32, i32, u32)> {
        value
            .split_whitespace()
            .map(|item| {
                let mut parts = item.split(',');
                (
                    parts.next().expect("a").parse().expect("a"),
                    parts.next().expect("b").parse().expect("b"),
                    hex_u32(parts.next().expect("t")),
                )
            })
            .collect()
    }

    fn hex_u32(text: &str) -> u32 {
        u32::from_str_radix(text, 16).expect("hex")
    }

    fn limit_hits() -> u64 {
        let needle = "ferroan_limit_hits_total{limit=\"physics.prim-cells\",action=\"refuse\"} ";
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(needle)?.parse().ok())
            .unwrap_or(0)
    }

    fn limits_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
    }
}

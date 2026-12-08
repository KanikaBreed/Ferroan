// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltPrim.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltConfig.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! Hull-list and triangle selection.
//!
//! `CookMeshShape` (`JoltScene.cs` 1282–1366) and `CookMeshShapeCore`
//! (1546–1722) choose the backend call. `CookHullList` (1972–2040) keeps
//! hulls of at least four points, in list order, and compounds them when
//! there is more than one. `CookAsHull` (`JoltPrim.cs` 253–254) and
//! `UseHullList` (262) are the flags. `HonourConvexMesh` defaults false
//! (`JoltConfig.cs` 106–108). A non-physical mesh under [`SMALL_MESH_SIDE`]
//! on every side is a box (1556–1562). An unfetched sculpt is the bounding
//! box (`CookPrimShape`, 1271–1275). `SharedShapeKey` (1751–1771) differs by
//! size bits and by cook kind. This row does not share a cook. Cells chosen
//! by cooked volume are not selected here.

use crate::mesh::{DecodedMesh, decode_mesh_asset};

/// `JoltScene.SmallMeshSide`. A non-physical mesh under this on every side is a box.
pub const SMALL_MESH_SIDE: f32 = 0.05;

/// `physics.asset-hull-limit` (the ferroan-diag catalog id): the hull count
/// an asset hull list may carry. Pin9's `JoltScene.MaxAssetHulls`
/// (`JoltScene.cs` 2054) mirrors the Second Life viewer upload's cap, and
/// `HullListWithinLimits` (2057–2065) refuses the whole list past it. The
/// shape store's hull compound cook (`native/shapes.rs`) bounds its hull
/// list at this same value, so the limit the refusal reports and the bound
/// that refuses can never drift apart.
pub(crate) const ASSET_HULL_LIMIT: usize = 256;

/// One backend call, in the order `CookMeshShapeCore` makes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookCall {
    pub line: String,
}

/// The shape handed to the backend, plus the key flags the prim computed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookChoice {
    pub cook_as_hull: bool,
    pub use_hull_list: bool,
    pub kind: String,
    pub hull_count: u32,
    pub shape_id: u32,
    pub calls: Vec<CookCall>,
}

/// `JoltPrim.CookAsHull`. `sculpt_mesh` is `SculptType.Mesh`.
pub fn cook_as_hull(body_physical: bool, shape: &str, sculpt_mesh: bool, honour: bool) -> bool {
    body_physical || (shape == "convex" && (!sculpt_mesh || honour))
}

/// `JoltPrim.UseHullList`.
pub fn use_hull_list(body_physical: bool, shape: &str) -> bool {
    body_physical && shape == "prim"
}

/// `SharedShapeKey.Equals` for a mesh asset (no profile parameters).
pub fn same_share_key(
    left_asset: &str,
    right_asset: &str,
    left: [u32; 3],
    right: [u32; 3],
    left_kind: &str,
    right_kind: &str,
) -> bool {
    left_asset == right_asset && left == right && left_kind == right_kind
}

/// The backend calls for one cook. `share` is false on this row, so a second
/// size is cooked again. A prim-cells choice is not represented: that path
/// waits on a cooked volume.
pub fn select_cook(
    body_physical: bool,
    shape: &str,
    sculpt: &str,
    honour: bool,
    size: [f32; 3],
    asset: &[u8],
) -> CookChoice {
    let mut backend = Ids::default();
    let mut choice = select_cook_with_backend(
        &mut backend,
        body_physical,
        shape,
        sculpt,
        honour,
        size,
        asset,
    );
    choice.calls = backend.calls;
    choice
}

/// Shape creation and reference release for one cook. A refused operation returns no handle.
pub trait CookBackend {
    fn box_shape(&mut self, half: [f32; 3]) -> u32;
    fn convex(&mut self, points: &[[f32; 3]]) -> Option<u32>;
    fn mesh(&mut self, points: &[[f32; 3]], indices: &[i32]) -> Option<u32>;
    fn compound(&mut self, children: &[u32]) -> Option<u32>;
    fn release(&mut self, shape: u32);
}

/// Apply the selector to a backend whose shape cooks can fail.
pub fn select_cook_with_backend(
    backend: &mut impl CookBackend,
    body_physical: bool,
    shape: &str,
    sculpt: &str,
    honour: bool,
    size: [f32; 3],
    asset: &[u8],
) -> CookChoice {
    let sculpt_mesh = sculpt == "Mesh";
    let as_hull = cook_as_hull(body_physical, shape, sculpt_mesh, honour);
    let hull_list = use_hull_list(body_physical, shape);
    let small = sculpt_mesh && !body_physical && size.iter().all(|v| *v < SMALL_MESH_SIDE);
    let mut choice = CookChoice {
        cook_as_hull: as_hull,
        use_hull_list: hull_list,
        kind: if small {
            "box(small mesh)"
        } else {
            "bbox(fallback)"
        }
        .to_owned(),
        hull_count: 1,
        shape_id: 0,
        calls: Vec::new(),
    };
    if sculpt_mesh
        && !small
        && let Some(decoded) = decode_mesh_asset(asset, size)
    {
        let (points, indices) = unique_points(&decoded.triangles);
        if points.len() >= 4 && indices.len() >= 3 && indices.len().is_multiple_of(3) {
            if hull_list
                && as_hull
                && let Some((id, count)) = hull_list_choice(backend, &decoded, size)
            {
                choice.kind = format!("hulls(asset x{count})");
                choice.hull_count = count;
                choice.shape_id = id;
                return choice;
            }
            let (id, kind) = if as_hull {
                (backend.convex(&points), "hull(mesher)")
            } else {
                (backend.mesh(&points, &indices), "mesh(mesher)")
            };
            if let Some(id) = id {
                choice.kind = kind.to_owned();
                choice.shape_id = id;
                return choice;
            }
        }
    }
    choice.shape_id = backend.box_shape(size.map(|v| v * 0.5));
    choice
}

fn hull_list_choice(
    backend: &mut impl CookBackend,
    decoded: &DecodedMesh,
    size: [f32; 3],
) -> Option<(u32, u32)> {
    let hulls = decoded.hulls.as_ref()?;
    let extent = hulls
        .len()
        .max(hulls.iter().map(Vec::len).max().unwrap_or(0));
    if extent > ASSET_HULL_LIMIT {
        ferroan_diag::refuse(
            ferroan_diag::PHYSICS_ASSET_HULL_LIMIT,
            ferroan_diag::Kind::Hard,
            ASSET_HULL_LIMIT as u64,
            extent as u64,
            "physics.mesh",
        );
        return None;
    }
    let mut children = Vec::with_capacity(hulls.len());
    for hull in hulls.iter().filter(|h| h.len() >= 4) {
        let scaled: Vec<_> = hull.iter().map(|p| scale(*p, size)).collect();
        if let Some(id) = backend.convex(&scaled) {
            children.push(id);
        }
    }
    match children.as_slice() {
        [] => None,
        [id] => Some((*id, 1)),
        _ => {
            let shape = backend.compound(&children);
            let count = children.len() as u32;
            for id in children {
                backend.release(id);
            }
            shape.map(|id| (id, count))
        }
    }
}

fn scale(point: [f32; 3], size: [f32; 3]) -> [f32; 3] {
    [point[0] * size[0], point[1] * size[1], point[2] * size[2]]
}

fn unique_points(triangles: &[[[f32; 3]; 3]]) -> (Vec<[f32; 3]>, Vec<i32>) {
    let mut points = Vec::new();
    let mut indices = Vec::new();
    let mut seen = std::collections::HashMap::new();
    for corner in triangles.iter().flatten() {
        let index = seen.entry(corner.map(f32::to_bits)).or_insert_with(|| {
            // The mesh decoder admits at most 65,536 vertices.
            let index = points.len() as i32;
            points.push(*corner);
            index
        });
        indices.push(*index);
    }
    (points, indices)
}

#[derive(Default)]
struct Ids {
    next: u32,
    calls: Vec<CookCall>,
    #[cfg(test)]
    refuse_convex: u32,
    #[cfg(test)]
    refuse_compound: bool,
}

impl Ids {
    fn alloc(&mut self) -> u32 {
        self.next = self.next.saturating_add(1);
        self.next
    }
}

impl CookBackend for Ids {
    fn box_shape(&mut self, half: [f32; 3]) -> u32 {
        let id = self.alloc();
        self.calls.push(CookCall {
            line: format!(
                "call box {id} {} {} {}",
                hex(half[0]),
                hex(half[1]),
                hex(half[2])
            ),
        });
        id
    }

    fn convex(&mut self, points: &[[f32; 3]]) -> Option<u32> {
        #[cfg(test)]
        if self.refuse_convex > 0 {
            self.refuse_convex -= 1;
            self.calls.push(CookCall {
                line: "refuse convex".to_owned(),
            });
            return None;
        }
        let id = self.alloc();
        let mut line = format!("call convex {id}");
        for point in points {
            push_point(&mut line, *point);
        }
        self.calls.push(CookCall { line });
        Some(id)
    }

    fn mesh(&mut self, points: &[[f32; 3]], indices: &[i32]) -> Option<u32> {
        let id = self.alloc();
        let mut line = format!("call mesh {id}");
        for point in points {
            push_point(&mut line, *point);
        }
        line.push_str(" indices");
        for index in indices {
            line.push(' ');
            line.push_str(&index.to_string());
        }
        self.calls.push(CookCall { line });
        Some(id)
    }

    fn compound(&mut self, children: &[u32]) -> Option<u32> {
        #[cfg(test)]
        if self.refuse_compound {
            self.calls.push(CookCall {
                line: "refuse compound".to_owned(),
            });
            return None;
        }
        let id = self.alloc();
        let mut line = format!("call compound {id}");
        for child in children {
            line.push(' ');
            line.push_str(&child.to_string());
        }
        self.calls.push(CookCall { line });
        Some(id)
    }

    fn release(&mut self, id: u32) {
        self.calls.push(CookCall {
            line: format!("call release {id}"),
        });
    }
}

fn push_point(line: &mut String, point: [f32; 3]) {
    for value in point {
        line.push(' ');
        line.push_str(&hex(value));
    }
}

fn hex(value: f32) -> String {
    format!("{:08X}", value.to_bits())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cook_selection_matches_the_pinned_backend_calls() {
        // The 257-hulls case reports `physics.asset-hull-limit`, an id the
        // shape store's bound test counts with equality assertions under the
        // crate-wide lock; every test that counts a shared id runs under it.
        let _guard = crate::terrain::test_refusal_lock();
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/cook-select/calls.txt");
        let text = std::fs::read_to_string(&path).expect("cook-select fixture");
        assert!(text.contains("method CookMeshShape\n"));
        assert!(text.contains("source JoltScene.cs 1282-1366\n"));
        assert!(text.contains("core JoltScene.cs 1546-1722\n"));
        assert!(text.contains("hull_list JoltScene.cs 1972-2040\n"));
        assert!(text.contains("key JoltScene.cs 1751-1771\n"));
        assert!(text.contains("small JoltScene.cs 1556-1562\n"));
        assert!(text.contains("honour JoltConfig.cs 106-108\n"));
        assert!(text.contains("share false\n"));
        assert!(text.contains("native not_called\n"));
        assert!(!text.contains("call scaled"));

        let size_a = bits3(&value(&text, "key_size_a "));
        let size_b = bits3(&value(&text, "key_size_b "));
        assert_eq!(
            size_a,
            [2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits()]
        );
        assert_eq!(
            size_b,
            [4.0f32.to_bits(), 6.0f32.to_bits(), 8.0f32.to_bits()]
        );
        let asset = value(&text, "key_asset ");
        assert_eq!(
            flag(&text, "key_same "),
            same_share_key(&asset, &asset, size_a, size_a, "Mesh", "Mesh")
        );
        assert_eq!(
            flag(&text, "key_size "),
            same_share_key(&asset, &asset, size_a, size_b, "Mesh", "Mesh")
        );
        assert_eq!(
            flag(&text, "key_mode "),
            same_share_key(&asset, &asset, size_a, size_a, "Mesh", "Hull")
        );
        assert_eq!(
            flag(&text, "key_list "),
            same_share_key(&asset, &asset, size_a, size_a, "Hull", "HullList")
        );

        let mut saw_cells = false;
        for case in text.split("\ncase ").skip(1) {
            let mut lines = case.lines();
            let name = lines.next().expect("case name");
            if name == "prim-cells" {
                let body: Vec<&str> = lines.collect();
                assert_eq!(body, ["volume-selected, waits on NS3", "calls 0"]);
                saw_cells = true;
                continue;
            }
            let fields = fields(lines);
            let size = bits3(fields.get("size").expect("size"));
            let asset_bytes = hex_bytes(fields.get("asset").expect("asset"));
            let body_physical = fields.get("body_physical").expect("body") == "true";
            let honour = fields.get("honour").expect("honour") == "true";
            let mut backend = Ids {
                refuse_convex: fields
                    .get("refuse_convex")
                    .map_or(0, |v| v.parse().unwrap()),
                refuse_compound: fields.get("refuse_compound").is_some(),
                ..Ids::default()
            };
            let choice = select_cook_with_backend(
                &mut backend,
                body_physical,
                fields.get("shape").expect("shape"),
                fields.get("sculpt").expect("sculpt"),
                honour,
                size.map(f32::from_bits),
                &asset_bytes,
            );
            assert_eq!(
                choice.cook_as_hull,
                fields.get("cook_as_hull").expect("flag") == "true",
                "{name}"
            );
            assert_eq!(
                choice.use_hull_list,
                fields.get("use_hull_list").expect("list") == "true",
                "{name}"
            );
            assert_eq!(
                choice.kind,
                fields.get("kind").expect("kind").to_owned(),
                "{name}"
            );
            assert_eq!(
                choice.hull_count,
                fields
                    .get("hull_count")
                    .expect("hulls")
                    .parse::<u32>()
                    .expect("count"),
                "{name}"
            );
            assert_eq!(
                choice.shape_id,
                fields
                    .get("shape_id")
                    .expect("id")
                    .parse::<u32>()
                    .expect("id"),
                "{name}"
            );
            let recorded: Vec<&str> = fields.calls.clone();
            let got: Vec<&str> = backend
                .calls
                .iter()
                .map(|call| call.line.as_str())
                .collect();
            assert_eq!(got, recorded, "{name}");
        }
        assert!(saw_cells);
    }

    fn value(text: &str, prefix: &str) -> String {
        text.lines()
            .find_map(|line| line.strip_prefix(prefix))
            .expect("prefix")
            .to_owned()
    }

    fn flag(text: &str, prefix: &str) -> bool {
        value(text, prefix) == "1"
    }

    fn bits3(text: &str) -> [u32; 3] {
        let mut out = [0; 3];
        for (slot, token) in text.split_whitespace().take(3).enumerate() {
            out[slot] = u32::from_str_radix(token, 16).expect("bits");
        }
        out
    }

    struct CaseFields<'a> {
        map: Vec<(&'a str, &'a str)>,
        calls: Vec<&'a str>,
    }

    impl<'a> CaseFields<'a> {
        fn get(&self, key: &str) -> Option<&'a str> {
            self.map
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| *value)
        }
    }

    fn fields(lines: std::str::Lines<'_>) -> CaseFields<'_> {
        let mut map = Vec::new();
        let mut calls = Vec::new();
        for line in lines {
            if line.starts_with("call ") || line.starts_with("refuse ") {
                calls.push(line);
            } else if let Some((key, value)) = line.split_once(' ') {
                map.push((key, value));
            } else if !line.is_empty() {
                map.push((line, ""));
            }
        }
        CaseFields { map, calls }
    }

    fn hex_bytes(text: &str) -> Vec<u8> {
        if text.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(text.len() / 2);
        let bytes = text.as_bytes();
        let mut i = 0;
        while i + 1 < bytes.len() {
            let hi = hex_nibble(bytes[i]);
            let lo = hex_nibble(bytes[i + 1]);
            out.push((hi << 4) | lo);
            i += 2;
        }
        out
    }

    fn hex_nibble(byte: u8) -> u8 {
        match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => 0,
        }
    }
}

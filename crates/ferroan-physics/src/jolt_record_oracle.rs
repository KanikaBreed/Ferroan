// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Structure of `fixtures/jolt-record`, the in-process harness `drop`
//! and the analytic-shape mass and ray recording.
//! Ordinary tests replay the committed files. They do not run the native.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

#[test]
fn drop_recording_keeps_the_pinned_structure() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-record");
    let file_manifest = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-file/manifest.txt"),
    )
    .unwrap();
    let manifest = std::fs::read_to_string(root.join("manifest.txt")).unwrap();
    assert_eq!(value(&manifest, "format "), "1");
    let revision = value(&manifest, "revision ");
    assert_eq!(revision.len(), 40);
    assert!(revision.chars().all(|ch| ch.is_ascii_hexdigit()));
    assert_eq!(revision, value(&file_manifest, "revision "));
    assert_eq!(value(&manifest, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&manifest, "scenario "), "drop");
    assert!(manifest.lines().any(|line| line == "drop"));

    let case_dir = root.join("drop");
    let provenance = read(&case_dir, "provenance.txt");
    let samples = read(&case_dir, "samples.txt");
    let events = read(&case_dir, "events.txt");
    let clock = read(&case_dir, "clock.txt");
    let config = read(&case_dir, "config.txt");
    let materials = read(&case_dir, "materials.txt");
    let providers = read(&case_dir, "providers.txt");
    let assets = read(&case_dir, "assets.txt");
    let cache = read(&case_dir, "cache.txt");
    for text in [
        &manifest,
        &provenance,
        &samples,
        &events,
        &clock,
        &config,
        &materials,
        &providers,
        &assets,
        &cache,
    ] {
        assert!(!text.contains("stock-1.0.4"), "{text}");
        assert!(!text.contains("stock-1.1.0"), "{text}");
        assert!(!text.contains("/home/"), "{text}");
        assert!(!text.contains("/mnt/"), "{text}");
        assert!(!text.contains("/tmp/"), "{text}");
    }

    assert_eq!(value(&provenance, "scenario "), "drop");
    assert_eq!(value(&provenance, "revision "), revision);
    assert_eq!(value(&provenance, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&provenance, "heartbeat "), "1/11");
    assert_eq!(value(&provenance, "rate_hz "), "11");
    assert_eq!(value(&provenance, "physics_rate_hz "), "0");
    assert_eq!(value(&provenance, "substepping "), "false");
    assert_eq!(value(&provenance, "step_source "), "one_step");
    assert_eq!(value(&provenance, "warmup_steps "), "1");
    assert_eq!(value(&provenance, "subscribe_ms "), "100");
    assert_eq!(value(&provenance, "native_file "), "libjoltc.so");
    assert_eq!(value(&provenance, "native_size "), "2701768");
    assert_eq!(
        value(&provenance, "native_sha256 "),
        "27EFC48C813E75294DA11EAF22618BC1E0A5426A50EDDE7870EF4A60C8E4288B"
    );
    assert_eq!(value(&provenance, "native_rid "), "linux-x64");
    assert_eq!(value(&provenance, "native_origin "), "Rebuilt");
    assert_eq!(value(&provenance, "package "), "JoltPhysics.Native");
    assert_eq!(value(&provenance, "package_version "), "1.1.0");
    assert_eq!(value(&provenance, "harness_commit "), revision);
    assert_eq!(value(&provenance, "first_heartbeat "), "0");
    assert_eq!(value(&provenance, "samples "), "31");
    assert_eq!(value(&provenance, "events "), "16");
    assert_eq!(value(&provenance, "phases "), "19");
    assert_eq!(value(&provenance, "provider_calls "), "6");
    assert_eq!(value(&provenance, "stock_providers "), "0");
    assert_eq!(value(&provenance, "seam_calls "), "6");
    assert_eq!(value(&provenance, "seam_forwarded "), "6");
    assert_eq!(value(&provenance, "body_local "), "1000");
    assert_eq!(value(&provenance, "body_handle "), "16777217");
    assert_eq!(value(&provenance, "effective_step_rate "), "00000000");
    assert_eq!(value(&provenance, "effective_warning "), "none");
    assert_eq!(value(&provenance, "effective_note "), "none");
    assert!(!provenance.contains("45 Hz"));

    let dt = format!("{:016X}", (1.0f64 / 11.0).to_bits());
    assert_eq!(value(&provenance, "dt_f64 "), dt);
    assert_eq!(value(&provenance, "first_t "), dt);
    assert_eq!(
        value(&provenance, "simulate_dt_f32 "),
        format!("{:08X}", ((1.0f64 / 11.0) as f32).to_bits())
    );

    let sample_lines: Vec<_> = samples.lines().skip(1).collect();
    assert_eq!(sample_lines.len(), 31);
    for line in &sample_lines {
        assert!(line.contains(" steps=1 "), "{line}");
        assert!(line.contains(" awake_bodies=1 "), "{line}");
        assert!(line.contains(" awake=1 "), "{line}");
        assert!(!line.contains(" active="), "{line}");
    }
    assert!(sample_lines[0].contains(&format!(" t={dt} ")));

    assert_eq!(
        events
            .lines()
            .filter(|line| line.starts_with("raw "))
            .count(),
        16
    );
    assert_eq!(
        events
            .lines()
            .filter(|line| line.starts_with("phase "))
            .count(),
        19
    );
    assert!(events.contains("collider=0 "));
    assert!(events.contains("phase=land-start"));

    let clock_lines: Vec<_> = clock.lines().skip(1).collect();
    assert_eq!(clock_lines.len(), 31);
    assert!(clock_lines[0].contains("step_ticks=unobserved"));
    assert!(
        clock_lines
            .iter()
            .any(|line| !line.contains("step_ticks=unobserved"))
    );

    assert!(config.contains("PhysicsStepRate 00000000\n"));
    assert!(config.contains("PhysicsStepRateSet true\n"));
    assert!(config.contains("DeterministicMode false\n"));
    assert!(config.contains("ThreadCount 0\n"));
    assert!(config.contains("CollisionSteps 6\n"));
    assert!(config.contains("VehicleBehaviour InWorldz\n"));
    assert!(config.contains(&format!("Gravity {:08X}\n", (-9.80665f32).to_bits())));

    assert!(materials.contains(&format!("friction {:08X}\n", 0.6f32.to_bits())));
    assert!(materials.contains(&format!("restitution {:08X}\n", 0.5f32.to_bits())));
    assert!(materials.contains(&format!("density {:08X}\n", 1000f32.to_bits())));
    assert!(materials.contains(&format!("gravity {:08X}\n", 1f32.to_bits())));
    assert!(materials.contains("buoyancy 00000000\n"));

    assert_eq!(
        providers,
        "format 1\nseam RecordingStepForceProvider\nstock_attached 0\n"
    );
    let empty = sha256(b"");
    assert_eq!(
        assets,
        format!("format 1\nbytes 0\nsha256 {empty}\nkind analytic-box\n")
    );
    assert_eq!(
        cache,
        format!("format 1\ncold true\nfiles_before 0\nfiles_after 0\ncontent_sha256 {empty}\n")
    );

    for name in [
        "samples",
        "events",
        "providers",
        "clock",
        "config",
        "materials",
        "assets",
        "cache",
    ] {
        let bytes = std::fs::read(case_dir.join(format!("{name}.txt"))).unwrap();
        let line = format!("channel {name} {}", sha256(&bytes));
        assert!(provenance.contains(&format!("{line}\n")), "{line}");
    }

    one_number_later(
        &clock,
        &read(&case_dir, "negative-clock.txt"),
        "input_ticks=",
    );
    one_number_later(
        &events,
        &read(&case_dir, "negative-collider.txt"),
        "collider=",
    );

    assert!(manifest.lines().any(|line| line == "analytic-envelope"));
    assert!(manifest.lines().any(|line| line == "falling"));
    assert!(manifest.lines().any(|line| line == "toggle"));
    assert!(manifest.lines().any(|line| line == "resize"));
    assert!(manifest.lines().any(|line| line == "pose"));
    assert!(manifest.lines().any(|line| line == "camera-cast"));
    assert!(manifest.lines().any(|line| line == "landing-ray"));
    let landing = std::fs::read_to_string(root.join("landing-ray.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!landing.contains(banned), "{banned}");
    }
    assert_eq!(value(&landing, "format "), "1");
    assert_eq!(value(&landing, "scenario "), "landing-ray");
    assert_eq!(value(&landing, "baseline "), "det-886e0886-linux-x64");
    assert!(landing.contains("case box ground "));
    assert!(landing.contains("cast box origin "));
    assert!(manifest.lines().any(|line| line == "rez-ray"));
    let rez = std::fs::read_to_string(root.join("rez-ray.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!rez.contains(banned), "{banned}");
    }
    assert_eq!(value(&rez, "format "), "1");
    assert_eq!(value(&rez, "scenario "), "rez-ray");
    assert_eq!(value(&rez, "baseline "), "det-886e0886-linux-x64");
    assert!(rez.contains("case terrain start "));
    assert!(rez.contains("cast terrain origin "));
    assert!(rez.contains("hit terrain id 0 "));
    let falling = std::fs::read_to_string(root.join("falling.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!falling.contains(banned), "{banned}");
    }
    assert_eq!(value(&falling, "format "), "1");
    assert_eq!(value(&falling, "scenario "), "falling");
    assert!(falling.contains("box full step 2 "));
    assert!(falling.contains("box half step 2 "));
    assert!(falling.contains("box seam step 2 "));
    assert!(manifest.lines().any(|line| line == "body-flags"));
    assert!(manifest.lines().any(|line| line == "targets"));
    assert!(manifest.lines().any(|line| line == "grab"));
    assert!(manifest.lines().any(|line| line == "hover-ground"));
    assert!(manifest.lines().any(|line| line == "hover-ground-east"));
    assert!(manifest.lines().any(|line| line == "hull-cells"));
    let hull_cells = std::fs::read_to_string(root.join("hull-cells.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!hull_cells.contains(banned), "{banned}");
    }
    assert_eq!(value(&hull_cells, "format "), "1");
    assert_eq!(value(&hull_cells, "cases "), "8");
    assert!(hull_cells.contains("case circle-square-hollow\n"));
    assert!(hull_cells.contains("case torus-hollow\n"));
    assert!(hull_cells.contains("build pairs_cooked "));
    assert!(hull_cells.contains("build winner sector "));
    assert!(manifest.lines().any(|line| line == "prim-cells"));
    let prim_cells = std::fs::read_to_string(root.join("prim-cells.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!prim_cells.contains(banned), "{banned}");
    }
    assert_eq!(value(&prim_cells, "format "), "1");
    assert_eq!(value(&prim_cells, "scenario "), "prim-cells");
    assert_eq!(value(&prim_cells, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&prim_cells, "terrain "), "41C80000");
    // Static | Dynamic: the terrain stays out of the filter, so a ray down an
    // open hole misses instead of answering on the ground.
    assert_eq!(value(&prim_cells, "filter "), "6");
    let count = |prefix: &str| {
        prim_cells
            .lines()
            .filter(|line| line.starts_with(prefix))
            .count()
    };
    // Four prims, four mass lines, and thirty rays each answered by one span:
    // twenty-eight hits and the two the open holes leave.
    assert_eq!(count("shape "), 4);
    assert_eq!(count("mass "), 4);
    assert_eq!(count("ray "), 30);
    assert_eq!(count("span "), 30);
    assert_eq!(count("hit "), 28);
    assert!(
        prim_cells
            .lines()
            .filter(|line| line.starts_with("span "))
            .all(|line| line == "span 3 1" || line == "span 3 0")
    );
    assert!(manifest.lines().any(|line| line == "hull-fallback"));
    let hull_fallback = std::fs::read_to_string(root.join("hull-fallback.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!hull_fallback.contains(banned), "{banned}");
    }
    assert_eq!(value(&hull_fallback, "format "), "1");
    assert_eq!(value(&hull_fallback, "scenario "), "hull-fallback");
    assert_eq!(value(&hull_fallback, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&hull_fallback, "terrain "), "41C80000");
    assert_eq!(value(&hull_fallback, "physics_rate_hz "), "0");
    // Static | Dynamic, as prim-cells: the terrain stays out of the filter.
    assert_eq!(value(&hull_fallback, "filter "), "6");
    assert_eq!(value(&hull_fallback, "parts "), "4");
    let count = |prefix: &str| {
        hull_fallback
            .lines()
            .filter(|line| line.starts_with(prefix))
            .count()
    };
    // Four parts each carrying a shape, build, mass and cook line, and
    // twenty-nine rays each answered by one span: twenty-four hits and the
    // five the fallback hull and the open notch leave — the prism's four
    // corner rays miss its hull where its box would answer, and the cut
    // box's notch ray misses its cells.
    assert_eq!(count("shape "), 4);
    assert_eq!(count("build "), 4);
    assert_eq!(count("mass "), 4);
    assert_eq!(count("cook "), 4);
    assert_eq!(count("ray "), 29);
    assert_eq!(count("span "), 29);
    assert_eq!(count("hit "), 24);
    assert!(
        hull_fallback
            .lines()
            .filter(|line| line.starts_with("span "))
            .all(|line| line == "span 3 1" || line == "span 3 0")
    );
    assert_eq!(hull_fallback.matches("kind hull(mesher)").count(), 3);
    assert_eq!(hull_fallback.matches("kind hulls(prim x2)").count(), 1);
    assert_eq!(hull_fallback.matches(" cells 1 cells_volume").count(), 3);
    assert_eq!(hull_fallback.matches(" cells 2 cells_volume").count(), 1);
    assert!(hull_fallback.contains("span 3 0\n"));
    assert_eq!(value(&hull_fallback, "cooked "), "1");
    assert_eq!(value(&hull_fallback, "notices "), "0");
    assert!(manifest.lines().any(|line| line == "convex"));
    let convex = std::fs::read_to_string(root.join("convex.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!convex.contains(banned), "{banned}");
    }
    assert_eq!(value(&convex, "format "), "1");
    assert_eq!(value(&convex, "scenario "), "convex");
    assert_eq!(value(&convex, "kind "), "hull(mesher)");
    assert_eq!(value(&convex, "hulls "), "1");
    assert_eq!(value(&convex, "mass_nonzero "), "1");
    assert_eq!(value(&convex, "asleep_before_deadline "), "1");
    assert!(manifest.lines().any(|line| line == "resize-cells"));
    let resize_cells = std::fs::read_to_string(root.join("resize-cells.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!resize_cells.contains(banned), "{banned}");
    }
    assert_eq!(value(&resize_cells, "format "), "1");
    assert_eq!(value(&resize_cells, "channel "), "harness");
    assert_eq!(value(&resize_cells, "scenario "), "resize-cells");
    assert_eq!(value(&resize_cells, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&resize_cells, "terrain "), "41C80000");
    // Static | Dynamic: the terrain stays out of the filter, so a ray down an
    // open hole misses instead of answering on the ground.
    assert_eq!(value(&resize_cells, "filter "), "6");
    assert_eq!(value(&resize_cells, "ray_span "), "3");
    assert_eq!(value(&resize_cells, "physics_rate_hz "), "0");
    assert_eq!(value(&resize_cells, "reads "), "2");
    let count = |prefix: &str| {
        resize_cells
            .lines()
            .filter(|line| line.starts_with(prefix))
            .count()
    };
    // Five cases at four phases each. The lone case places one part and reads
    // it at all four; the link case places a root and a child and reads both;
    // the linkroot case places a hollow root and two plain children, reads all
    // three, and writes its two changes to the root; the cyl case places a root
    // and a 1 x 1 x 2 box child and writes its two changes to the child; the
    // cylroot case reverses the cylinder case's roles — a 1 x 1 x 2 box root
    // with a plain box child welded under it — and writes its two changes to
    // the root. So five `part` lines for the linkroot case, four for each
    // cylinder case's two changes plus its two placed parts, three or four for
    // the others; forty `state` and `cook` lines, twenty `touch` lines, and
    // four rays at every phase of all five.
    assert_eq!(count("part "), 20);
    assert_eq!(count("state "), 40);
    assert_eq!(count("cook "), 40);
    assert_eq!(count("touch "), 20);
    assert_eq!(count("ray "), 80);
    assert_eq!(count("span "), 80);
    // Eighty-eight hits over the eighty rays — one hit per ray, the child's
    // own body before the first weld and the compound's from then on — and the
    // two watches' nine collision updates: the lone part's land starts at the
    // first step and ends at the second, the link case's compound collides from
    // the second, and the linkroot, cyl and cylroot cases' weightless linksets
    // report nothing touching in the four beats, so their watch logs are empty
    // and their removal is the handles.
    assert_eq!(count("hit "), 88);
    assert_eq!(count("watch "), 9);
    // The watch lines per case as well as in total: a line that vanishes from
    // one case or moves to another leaves the total standing, and the empty
    // linkroot, cyl and cylroot logs are facts of their own — the weightless
    // linksets report nothing touching in the four beats, and their removals
    // are witnessed by the handles alone. A regeneration that starts giving
    // them watch lines, or that trades one case's lines for another's, has to
    // fail here.
    assert_eq!(count("watch lone "), 4);
    assert_eq!(count("watch link "), 5);
    assert_eq!(count("watch linkroot "), 0);
    assert_eq!(count("watch cyl "), 0);
    assert_eq!(count("watch cylroot "), 0);
    assert!(
        resize_cells
            .lines()
            .filter(|line| line.starts_with("span "))
            .all(|line| line.split_whitespace().nth(4) == Some("3")),
        "every ray was cast over the recorded span"
    );
    // The holes, and the shape change that closes one: a hollow box's middle
    // misses on the cells, a cut box's middle is solid and its notch misses.
    assert!(resize_cells.contains("span lone placed middle 3 0\n"));
    assert!(resize_cells.contains("span link resting middle 3 0\n"));
    assert!(resize_cells.contains("span link notched middle 3 1\n"));
    assert!(resize_cells.contains("span link notched notch 3 0\n"));
    // The parent. Before the weld the two parts are two bodies and no hit names
    // a struck child; once the compound exists every hit on it names the root as
    // its body and the part it struck as its child.
    let child_of = |prefix: &str| {
        resize_cells
            .lines()
            .filter(|line| line.starts_with(prefix))
            .map(|line| {
                line.split_whitespace()
                    .nth(6)
                    .expect("a hit carries its struck child")
                    .to_owned()
            })
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert!(
        child_of("hit link placed ").iter().all(|id| id == "0"),
        "an unwelded part is not a struck child"
    );
    assert!(
        child_of("hit link resting ").iter().any(|id| id != "0"),
        "the compound named no struck child"
    );
    // The removal. A lone part keeps the body `Rebuild` swaps the shape onto, so
    // all four of its phases read one handle; a welded part marks its root and
    // `RebuildCompoundNow` replaces the root's body, so the link case's three
    // phases read three.
    let handle = |prefix: &str| {
        resize_cells
            .lines()
            .find(|line| line.starts_with(prefix))
            .and_then(|line| line.split_whitespace().nth(5).map(str::to_owned))
            .unwrap_or_else(|| panic!("no line for {prefix}"))
    };
    let lone: std::collections::BTreeSet<String> = ["placed", "resting", "shrunk", "notched"]
        .iter()
        .map(|phase| handle(&format!("state lone {phase} hollow ")))
        .collect();
    assert_eq!(lone.len(), 1, "the lone part's body was replaced: {lone:?}");
    let roots: std::collections::BTreeSet<String> = ["resting", "shrunk", "notched"]
        .iter()
        .map(|phase| handle(&format!("state link {phase} root ")))
        .collect();
    assert_eq!(roots.len(), 3, "the compound was not rebuilt: {roots:?}");
    // The third case changes the compound root itself, so its body is replaced at
    // every phase — once by the weld and once by each of its two changes — and
    // its own cells are what the rays read: the hollow middle stays open through
    // the size change and closes when its shape becomes the cut box, and the wedge
    // `ProfileBegin` 9375 removes is over its cells in the first three phases and
    // gone in the last.
    let three_roots: std::collections::BTreeSet<String> =
        ["placed", "resting", "shrunk", "notched"]
            .iter()
            .map(|phase| handle(&format!("state linkroot {phase} root ")))
            .collect();
    assert_eq!(
        three_roots.len(),
        4,
        "the compound root's body was kept across a re-cook: {three_roots:?}"
    );
    for (phase, middle, notch) in [
        ("placed", "0", "1"),
        ("resting", "0", "1"),
        ("shrunk", "0", "1"),
        ("notched", "1", "0"),
    ] {
        assert!(
            resize_cells.contains(&format!("span linkroot {phase} middle 3 {middle}\n")),
            "the root's own middle did not read {middle} at {phase}"
        );
        assert!(
            resize_cells.contains(&format!("span linkroot {phase} notch 3 {notch}\n")),
            "the root's own notch did not read {notch} at {phase}"
        );
    }
    // The east child is never edited, and it moves from a body of its own into
    // its root's compound at the first weld and stays there: the root as the
    // struck body's user data and the child as its struck child from `resting` on.
    for (phase, user, struck) in [
        ("placed", "7606", "0"),
        ("resting", "7604", "7606"),
        ("shrunk", "7604", "7606"),
        ("notched", "7604", "7606"),
    ] {
        let words: Vec<String> = resize_cells
            .lines()
            .find(|line| line.starts_with(&format!("hit linkroot {phase} sibling ")))
            .unwrap_or_else(|| panic!("no sibling hit at {phase}"))
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        assert_eq!(words[5], user, "the sibling ray's body at {phase}");
        assert_eq!(
            words[6], struck,
            "the sibling ray's struck child at {phase}"
        );
    }
    // The fourth case is the cylinder re-cook the fix round added. The child's
    // own cook is the cylinder fast path where the Shape change put it and the
    // box at the two ends; its size never moves — the Shape setter does not
    // touch it; the root's body is replaced at every phase, once by the weld
    // and once by each of the two changes; and the rays tell the upright
    // cylinder from one placed without its axis correction: the cap and the
    // wall answer where the box's top answered, and the flank answers the
    // cylinder's round shoulder a fifth of a metre inside the box's flat face
    // and comes back to the face with the box.
    let cyl_roots: std::collections::BTreeSet<String> = ["placed", "resting", "cyl", "boxed"]
        .iter()
        .map(|phase| handle(&format!("state cyl {phase} root ")))
        .collect();
    assert_eq!(
        cyl_roots.len(),
        4,
        "the cylinder case's compound was not rebuilt at every phase: {cyl_roots:?}"
    );
    for (phase, kind) in [
        ("placed", "box"),
        ("resting", "box"),
        ("cyl", "cylinder"),
        ("boxed", "box"),
    ] {
        assert!(
            resize_cells
                .lines()
                .any(|line| line.starts_with(&format!("cook cyl {phase} child "))
                    && line.ends_with(&format!("kind {kind}"))),
            "the child's cook was not {kind} at {phase}"
        );
    }
    for phase in ["placed", "resting", "cyl", "boxed"] {
        assert!(
            resize_cells.contains(&format!("span cyl {phase} cap 3 1\n"))
                && resize_cells.contains(&format!("span cyl {phase} flank 3 1\n")),
            "the cylinder case's cap or flank ray stopped answering at {phase}"
        );
    }
    let flank_distance = |phase: &str| {
        resize_cells
            .lines()
            .find(|line| line.starts_with(&format!("hit cyl {phase} flank ")))
            .and_then(|line| line.split_whitespace().nth(7))
            .map(|word| f32::from_bits(u32::from_str_radix(word, 16).unwrap()))
            .unwrap_or_else(|| panic!("no flank hit at {phase}"))
    };
    assert!(
        (flank_distance("cyl") - flank_distance("resting")).abs() >= 0.05,
        "the flank ray did not read the cylinder's round shoulder: {} then {}",
        flank_distance("resting"),
        flank_distance("cyl")
    );
    assert!(
        (flank_distance("boxed") - flank_distance("resting")).abs() <= 1e-4,
        "the change back did not restore the box's face"
    );
    // From `resting` on the compound answers for the child: the cap, wall and
    // flank hits all name it as their struck child, and the root's own top
    // names the root.
    let mut cyl_struck: std::collections::BTreeSet<String> = Default::default();
    for phase in ["resting", "cyl", "boxed"] {
        for ray in ["cap", "wall", "flank"] {
            for id in child_of(&format!("hit cyl {phase} {ray} ")) {
                cyl_struck.insert(id);
            }
        }
    }
    assert!(
        cyl_struck.iter().all(|id| id == "7608"),
        "the child's rays did not all name it as the struck child: {cyl_struck:?}"
    );
    // The fifth case is the same re-cook with the compound root as the edited
    // part. The readout answers the prim rotation whether the correction is
    // new or stale — the rebuild bakes it into the body it creates and the
    // drain undoes it either way — so the rebuild's geometry is the witness:
    // the root's own cook is the cylinder fast path where the Shape change put
    // it and the box at the two ends, the witness child's never is, the root's
    // body is replaced at every phase, and the rays tell the upright cylinder
    // from one placed without its correction exactly as the fourth case's do,
    // with the sibling ray naming the untouched child the compound carries.
    let cylroot_roots: std::collections::BTreeSet<String> = ["placed", "resting", "cyl", "boxed"]
        .iter()
        .map(|phase| handle(&format!("state cylroot {phase} root ")))
        .collect();
    assert_eq!(
        cylroot_roots.len(),
        4,
        "the cylinder root case's compound was not rebuilt at every phase: {cylroot_roots:?}"
    );
    for (phase, kind) in [
        ("placed", "box"),
        ("resting", "box"),
        ("cyl", "cylinder"),
        ("boxed", "box"),
    ] {
        assert!(
            resize_cells.lines().any(|line| line
                .starts_with(&format!("cook cylroot {phase} root "))
                && line.ends_with(&format!("kind {kind}"))),
            "the cylinder root case's root cook was not {kind} at {phase}"
        );
        assert!(
            resize_cells.lines().any(|line| line
                .starts_with(&format!("cook cylroot {phase} child "))
                && line.ends_with("kind box")),
            "the cylinder root case's witness child cook was not the box at {phase}"
        );
    }
    for phase in ["placed", "resting", "cyl", "boxed"] {
        assert!(
            resize_cells.contains(&format!("span cylroot {phase} cap 3 1\n"))
                && resize_cells.contains(&format!("span cylroot {phase} flank 3 1\n"))
                && resize_cells.contains(&format!("span cylroot {phase} sibling 3 1\n")),
            "the cylinder root case's cap, flank or sibling ray stopped answering at {phase}"
        );
    }
    let cylroot_flank = |phase: &str| {
        resize_cells
            .lines()
            .find(|line| line.starts_with(&format!("hit cylroot {phase} flank ")))
            .and_then(|line| line.split_whitespace().nth(7))
            .map(|word| f32::from_bits(u32::from_str_radix(word, 16).unwrap()))
            .unwrap_or_else(|| panic!("no cylroot flank hit at {phase}"))
    };
    assert!(
        (cylroot_flank("cyl") - cylroot_flank("resting")).abs() >= 0.05,
        "the cylinder root case's flank ray did not read the round shoulder: {} then {}",
        cylroot_flank("resting"),
        cylroot_flank("cyl")
    );
    assert!(
        (cylroot_flank("boxed") - cylroot_flank("resting")).abs() <= 1e-4,
        "the cylinder root case's change back did not restore the box's face"
    );
    // From `resting` on the compound answers for the root's geometry: the cap,
    // wall and flank hits all name the root as their struck child, and the
    // sibling ray names the untouched child instead.
    let mut cylroot_struck: std::collections::BTreeSet<String> = Default::default();
    for phase in ["resting", "cyl", "boxed"] {
        for ray in ["cap", "wall", "flank"] {
            for id in child_of(&format!("hit cylroot {phase} {ray} ")) {
                cylroot_struck.insert(id);
            }
        }
    }
    assert!(
        cylroot_struck.iter().all(|id| id == "7609"),
        "the root's rays did not all name it as the struck child: {cylroot_struck:?}"
    );
    let mut cylroot_sibling: std::collections::BTreeSet<String> = Default::default();
    for phase in ["resting", "cyl", "boxed"] {
        for id in child_of(&format!("hit cylroot {phase} sibling ")) {
            cylroot_sibling.insert(id);
        }
    }
    assert!(
        cylroot_sibling.iter().all(|id| id == "7610"),
        "the sibling ray did not name the untouched child: {cylroot_sibling:?}"
    );
    assert!(manifest.lines().any(|line| line == "complexity"));
    let complexity = std::fs::read_to_string(root.join("complexity.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!complexity.contains(banned), "{banned}");
    }
    assert_eq!(value(&complexity, "format "), "1");
    assert_eq!(value(&complexity, "scenario "), "complexity");
    assert_eq!(value(&complexity, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&complexity, "terrain "), "41C80000");
    // The clamp the setting read carries: a negative limit arrives as the
    // default 0 with the warning, and the default arrives with none.
    assert!(complexity.contains("config default raw - value 0 warns 0\n"));
    assert!(complexity.contains("config set raw 256 value 256 warns 0\n"));
    assert!(complexity.contains("config negative raw -3 value 0 warns 1\n"));
    let cx_lines = |prefix: &str| {
        complexity
            .lines()
            .filter(|line| line.starts_with(prefix))
            .count()
    };
    // Twelve module cases, eleven framework cases, the eight heard details
    // and the nine alert lines the cumulative re-reads hold; seven counts
    // at no limit, and one object total seen from the root and its child.
    assert_eq!(cx_lines("case "), 12);
    assert_eq!(cx_lines("fcase "), 11);
    assert_eq!(cx_lines("heard "), 8);
    assert_eq!(cx_lines("alert "), 9);
    assert_eq!(cx_lines("count "), 7);
    assert_eq!(cx_lines("object "), 1);
    assert_eq!(cx_lines("object-child "), 1);
    let toggle = std::fs::read_to_string(root.join("toggle.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!toggle.contains(banned), "{banned}");
    }
    assert_eq!(value(&toggle, "format "), "1");
    assert_eq!(value(&toggle, "scenario "), "toggle");
    assert!(toggle.contains("phase born "));
    assert!(toggle.contains("phase static "));
    assert!(toggle.contains("phase dynamic "));
    assert!(toggle.contains("phase phantom "));
    assert!(toggle.contains("phase through "));
    assert!(toggle.contains("phase sensor "));
    assert!(manifest.lines().any(|line| line == "toggle-cells"));
    let toggle_cells = std::fs::read_to_string(root.join("toggle-cells.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!toggle_cells.contains(banned), "{banned}");
    }
    assert_eq!(value(&toggle_cells, "format "), "1");
    assert_eq!(value(&toggle_cells, "channel "), "harness");
    assert_eq!(value(&toggle_cells, "scenario "), "toggle-cells");
    assert_eq!(value(&toggle_cells, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&toggle_cells, "rate_hz "), "11");
    assert_eq!(value(&toggle_cells, "physics_rate_hz "), "0");
    assert_eq!(value(&toggle_cells, "reads "), "2");
    assert_eq!(value(&toggle_cells, "beats "), "1 5");
    // Flat 25 m terrain, and the rate-0 harness's collision steps.
    assert_eq!(value(&toggle_cells, "terrain "), "41C80000");
    assert!(toggle_cells.contains("source_physical JoltPrim.cs 1168-1221\n"));
    assert!(toggle_cells.contains("source_create JoltPrim.cs 531-657\n"));
    assert!(toggle_cells.contains("source_drain JoltPrim.cs 678-727\n"));
    assert!(toggle_cells.contains("source_cook JoltScene.cs 1217-1290 1691-1712\n"));
    // Three prims, three phases each: three shape lines and nine of each read.
    let count = |prefix: &str| {
        toggle_cells
            .lines()
            .filter(|line| line.starts_with(prefix))
            .count()
    };
    assert_eq!(count("shape "), 3);
    assert_eq!(count("phase "), 9);
    assert_eq!(count("body "), 9);
    assert_eq!(count("mass "), 9);
    // The re-cook: the convex cells when physical, the triangle mesh when not.
    assert!(toggle_cells.contains(" kind hulls(prim x"));
    assert!(toggle_cells.contains(" kind mesh(mesher)"));
    let resize = std::fs::read_to_string(root.join("resize.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!resize.contains(banned), "{banned}");
    }
    assert_eq!(value(&resize, "format "), "1");
    assert_eq!(value(&resize, "scenario "), "resize");
    assert!(resize.contains("mass box1 "));
    assert!(resize.contains("mass sphere "));
    assert!(resize.contains("actor small step 3 "));
    assert!(resize.contains("include "));
    let pose = std::fs::read_to_string(root.join("pose.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!pose.contains(banned), "{banned}");
    }
    assert_eq!(value(&pose, "format "), "1");
    assert_eq!(value(&pose, "scenario "), "pose");
    assert!(pose.contains("support before "));
    assert!(pose.contains("support moved "));
    assert!(pose.contains("support turned "));
    assert!(pose.contains("support rejected "));
    assert!(pose.contains("support stepped "));
    assert!(pose.contains("carriers 1\n"));
    assert!(pose.contains("box asleep "));
    assert!(pose.contains("box woken "));
    assert!(pose.contains("box after "));
    assert!(manifest.lines().any(|line| line == "keyframed"));
    let keyframed = std::fs::read_to_string(root.join("keyframed.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!keyframed.contains(banned), "{banned}");
    }
    assert!(keyframed.len() < 65_536);
    assert_eq!(value(&keyframed, "format "), "1");
    assert_eq!(value(&keyframed, "channel "), "harness");
    assert_eq!(value(&keyframed, "scenario "), "keyframed");
    assert_eq!(value(&keyframed, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&keyframed, "rate_hz "), "11");
    assert_eq!(value(&keyframed, "physics_rate_hz "), "45");
    assert_eq!(value(&keyframed, "reads "), "2");
    // No rider: support and riders are P3.75, so the channel compares the
    // kinematic body's own pose in free flight.
    assert_eq!(value(&keyframed, "carriers "), "0");
    assert_eq!(value(&keyframed, "heartbeat "), "3DBA2E8C");
    // One physics step at 45 Hz, and the solver slices CollisionStepsAt gives it.
    assert_eq!(value(&keyframed, "step_seconds "), "3CB60B61");
    assert_eq!(value(&keyframed, "collision_steps "), "2");
    assert!(keyframed.contains("source_scene JoltScene.cs 3107-3119\n"));
    assert!(keyframed.contains("source_step JoltPrim.Kinematic.cs 360-434\n"));
    assert!(keyframed.contains("source_set JoltPrim.cs 1046-1082\n"));
    assert!(keyframed.contains("source_series JoltPrim.Kinematic.cs 191-258\n"));
    assert!(keyframed.contains("source_clock JoltScene.cs 260-273\n"));
    assert!(keyframed.contains("source_toggle JoltPrim.cs 1168-1221\n"));
    assert!(keyframed.contains("source_create JoltPrim.cs 531-657\n"));
    // The mechanism's constants, as Pin9 declares them.
    for (name, bits) in [
        ("jump_distance ", "40800000"),
        ("jump_speed ", "42200000"),
        ("set_slack ", "3DCCCCCD"),
        ("speed_window ", "4"),
        ("follow_band ", "3D23D70A"),
        ("coast_beats ", "1"),
        ("track_gap_beats ", "3FC00000"),
        ("max_gap_seconds ", "3E800000"),
        ("quiet_seconds ", "3F000000"),
        ("first_set_speed ", "40400000"),
        ("jump_angle ", "3FC90FDB"),
    ] {
        assert_eq!(value(&keyframed, name), bits, "{name}");
    }
    // Each run starts on a fixed body, the series makes it kinematic, one
    // heartbeat covers more than one step, and the quiet time ends it. The zero
    // run also records a heartbeat that takes no step while a pose waits.
    for run in [
        "glide", "track", "band", "jump", "turn", "zero", "restart", "physical",
    ] {
        let beats: Vec<&str> = keyframed
            .lines()
            .filter(|line| line.starts_with(&format!("{run} beat ")))
            .collect();
        assert!(!beats.is_empty(), "{run}");
        assert!(beats[0].contains(" kinematic 0 "), "{run} beat 0");
        assert!(
            beats.iter().any(|line| line.contains(" kinematic 1 ")),
            "{run} never went kinematic"
        );
        assert!(
            beats.last().unwrap().contains(" kinematic 0 "),
            "{run} never ended"
        );
        assert!(
            beats
                .iter()
                .any(|line| line.contains(" n 5 ") && line.contains(" covered 3DE38E39 ")),
            "{run} never covered more than one step"
        );
    }
    // The band run's long set leaves the body a KinematicFollowBand from the
    // pose rather than on it. A recording whose sets were all the same length
    // would sit on the actor every beat and never reach the clamp, so the run
    // that exercises it is pinned here and not only in the replay.
    fn bits_of(line: &str, key: &str) -> u32 {
        let mut fields = line.split_ascii_whitespace();
        while let Some(field) = fields.next() {
            if field == key {
                return u32::from_str_radix(fields.next().unwrap_or("0"), 16).unwrap();
            }
        }
        panic!("{key} missing");
    }
    fn handle_of(line: &str) -> &str {
        let mut fields = line.split_ascii_whitespace();
        while let Some(field) = fields.next() {
            if field == "handle" {
                return fields.next().unwrap_or("0");
            }
        }
        panic!("handle missing");
    }
    let mut held = 0.0f32;
    for line in keyframed.lines().filter(|l| l.starts_with("band beat ")) {
        let gap = f32::from_bits(bits_of(line, "ax")) - f32::from_bits(bits_of(line, "px"));
        held = held.max(gap.abs());
    }
    assert!(held > 0.03, "the band run never held the body off the pose");
    // The turn run's half turn about Z lands on the running series: the body is
    // put at the pose with the new orientation and no velocity, the speeds are
    // forgotten, and the series goes on. A port that dropped the angle branch
    // would follow the turn instead and leave a velocity behind, so the beat
    // that takes it is pinned here and not only in the replay.
    let turn_beats: Vec<&str> = keyframed
        .lines()
        .filter(|l| l.starts_with("turn beat "))
        .collect();
    let turned = turn_beats
        .iter()
        .position(|line| {
            bits_of(line, "kinematic") == 1
                && bits_of(line, "qz") == 0x3F80_0000
                && bits_of(line, "qx") == 0
                && bits_of(line, "qy") == 0
                && bits_of(line, "qw") == 0
        })
        .unwrap_or_else(|| panic!("the turn run never turned the body"));
    let line = turn_beats[turned];
    assert_eq!(bits_of(line, "vx"), 0, "{line}");
    assert_eq!(bits_of(line, "vy"), 0, "{line}");
    assert_eq!(bits_of(line, "vz"), 0, "{line}");
    assert_eq!(bits_of(line, "px"), bits_of(line, "ax"), "{line}");
    assert_eq!(bits_of(line, "window"), 0, "{line}");
    assert_eq!(bits_of(line, "moving"), 0, "{line}");
    assert_eq!(bits_of(line, "series"), 1, "{line}");
    assert!(
        turn_beats[turned + 1..]
            .iter()
            .any(|line| bits_of(line, "kinematic") == 1 && bits_of(line, "window") != 0),
        "the series never went on after the turn"
    );
    // The restart run's second burst arrives after the quiet time has ended the
    // first series on a fixed body: the first kinematic beat after that end is a
    // new series on a body of its own, a handle the end did not have, the body
    // moves on it, and the quiet time ends it again. A move state that outlived
    // the first series would route the burst's sets to a pose nobody steps and
    // leave every beat after the end fixed, so the beats are pinned here and not
    // only in the replay.
    let restart_beats: Vec<&str> = keyframed
        .lines()
        .filter(|l| l.starts_with("restart beat "))
        .collect();
    let ended = restart_beats
        .windows(2)
        .position(|w| bits_of(w[0], "kinematic") == 1 && bits_of(w[1], "kinematic") == 0)
        .map(|i| i + 1)
        .unwrap_or_else(|| panic!("the restart run never ended the first series"));
    let restarted = ended
        + 1
        + restart_beats[ended + 1..]
            .iter()
            .position(|line| bits_of(line, "kinematic") == 1)
            .unwrap_or_else(|| panic!("the second series never began after the end"));
    assert_ne!(
        handle_of(restart_beats[restarted]),
        handle_of(restart_beats[ended]),
        "the second series did not remake the body"
    );
    assert!(
        restart_beats[restarted..]
            .iter()
            .any(|line| bits_of(line, "kinematic") == 1
                && bits_of(line, "px") != bits_of(restart_beats[restarted], "px")),
        "the second series never moved the body"
    );
    assert!(
        restart_beats[restarted..]
            .iter()
            .any(|line| bits_of(line, "kinematic") == 0),
        "the second series never ended on a fixed body"
    );
    // The physical run toggles the prim inside its series and sets it once more
    // after. While the prim is physical the body is a dynamic one and the series is
    // kept, made where the object is with the velocity the actor carries — none here,
    // because no drain ever wrote one for a prim that has never been physical,
    // `ApplyStepState` returning at once for a kinematic body and a static one never
    // being active — so it holds the pose's x and falls in z with nothing in x or y:
    // beats 9 and 10 are `kinematic 0` on handle `50331649` at `px 43010000`, beat 8's
    // `ax`, with `pz 41C7A6CD` then `41C6AF3C`. Toggled back on beat 11 it is
    // kinematic on a body of its own (`67108865`), at rest, where the fall left it,
    // and the next set is a pose the body glides to, out to `43014000` and up to
    // `41C80000`. A port that drops the series across the toggle leaves this body
    // kinematic with no move to follow, so it never ends and the set only moves it;
    // one that recreates where the body trailed, or carries the move velocity into
    // the dynamic body, or keeps the fall's velocity in the kinematic one, moves it in
    // x or in z.
    let physical_beats: Vec<&str> = keyframed
        .lines()
        .filter(|l| l.starts_with("physical beat "))
        .collect();
    let window = physical_beats
        .windows(2)
        .position(|w| bits_of(w[0], "kinematic") == 1 && bits_of(w[1], "kinematic") == 0)
        .map(|i| i + 1)
        .unwrap_or_else(|| panic!("the physical run never went physical inside its series"));
    let back_at = physical_beats[window..]
        .windows(2)
        .position(|w| bits_of(w[0], "kinematic") == 0 && bits_of(w[1], "kinematic") == 1)
        .map(|i| window + i + 1)
        .unwrap_or_else(|| panic!("the physical run never came back kinematic"));
    // The scan that found `window` starts at beat 0 and returns an index plus one,
    // so it is never 0 and `window > 0` could not fire. What the comparisons below
    // read is `before`, and a run whose window opens on its first beat has no
    // kinematic beat before it to read the actor's `ax` from.
    assert!(
        window > 1,
        "the physical window opens the run, with no kinematic beat before it"
    );
    let before = physical_beats[window - 1];
    assert_eq!(
        bits_of(before, "kinematic"),
        1,
        "{before} the beat before the window is not a kinematic one"
    );
    for beat in &physical_beats[window..back_at] {
        assert_eq!(
            bits_of(beat, "series"),
            1,
            "{beat} the window ended the series"
        );
        assert_ne!(
            handle_of(beat),
            handle_of(before),
            "{beat} the toggle did not remake the body"
        );
        assert_eq!(
            bits_of(beat, "vx"),
            0,
            "{beat} the body carried the move velocity"
        );
        assert_eq!(
            bits_of(beat, "vy"),
            0,
            "{beat} the body carried the move velocity"
        );
        assert_eq!(
            bits_of(beat, "px"),
            bits_of(before, "ax"),
            "{beat} the body was not made where the object is"
        );
        assert_eq!(
            bits_of(beat, "px"),
            bits_of(beat, "ax"),
            "{beat} the actor is not the body"
        );
        assert!(
            f32::from_bits(bits_of(beat, "pz")) < f32::from_bits(bits_of(before, "pz")),
            "{beat} the dynamic body did not fall"
        );
    }
    let back = physical_beats[back_at];
    assert_eq!(
        bits_of(back, "series"),
        1,
        "{back} the series did not survive the toggle"
    );
    assert_ne!(
        handle_of(back),
        handle_of(physical_beats[window]),
        "{back} the toggle back did not remake the body"
    );
    assert_eq!(
        bits_of(back, "vx"),
        0,
        "{back} the kinematic body was not made at rest"
    );
    assert_eq!(
        bits_of(back, "vy"),
        0,
        "{back} the kinematic body was not made at rest"
    );
    assert_eq!(
        bits_of(back, "vz"),
        0,
        "{back} the kinematic body was not made at rest"
    );
    let mut moved = false;
    let mut ended = false;
    for beat in &physical_beats[back_at + 1..] {
        if bits_of(beat, "kinematic") == 0 {
            ended = true;
            break;
        }
        if bits_of(beat, "px") != bits_of(back, "px") {
            moved = true;
        }
    }
    assert!(moved, "the body never moved after the toggle");
    assert!(ended, "the series never ended after the toggle");
    assert!(keyframed.contains("zero beat 6 step0 n 0 steps 16 "));
    let flags = std::fs::read_to_string(root.join("body-flags.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!flags.contains(banned), "{banned}");
    }
    assert_eq!(value(&flags, "format "), "1");
    assert_eq!(value(&flags, "scenario "), "body-flags");
    assert!(flags.contains("state stay beat 0 "));
    assert!(flags.contains("state fall beat 9 "));
    assert!(flags.contains("state phantom beat 9 "));
    assert!(flags.contains("state detect beat 1 "));
    assert!(flags.contains("state detect beat 2 "));
    assert!(flags.contains("state leave-overlap-b beat 1 "));
    assert!(flags.contains("source_persist JoltPhysicsBackend.cs 1628-1635\n"));
    assert!(flags.contains("leaving_z "));
    assert!(flags.contains("state held beat 9 "));
    assert!(manifest.lines().any(|line| line == "terrain-refusal"));
    assert!(manifest.lines().any(|line| line == "mesh"));
    let mesh = std::fs::read_to_string(root.join("mesh.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!mesh.contains(banned), "{banned}");
    }
    assert!(mesh.len() < 65_536);
    assert_eq!(value(&mesh, "format "), "1");
    assert_eq!(value(&mesh, "channel "), "harness");
    assert_eq!(value(&mesh, "scenario "), "mesh");
    assert_eq!(value(&mesh, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&mesh, "rate_hz "), "11");
    assert_eq!(value(&mesh, "physics_rate_hz "), "0");
    assert_eq!(value(&mesh, "reads "), "2");
    assert_eq!(value(&mesh, "retry_ms "), "600000");
    assert_eq!(value(&mesh, "mesher "), "Meshmerizer");
    assert_eq!(value(&mesh, "mesher_off "), "none");
    assert!(mesh.contains("source_request JoltScene.cs 2107-2136\n"));
    assert!(mesh.contains("source_received JoltScene.cs 2140-2174\n"));
    assert!(mesh.contains("source_failed JoltScene.cs 2176-2189\n"));
    assert!(mesh.contains("source_small JoltScene.cs 1556-1562\n"));
    assert!(mesh.contains("source_nomesher JoltScene.cs 1563-1568\n"));
    assert!(mesh.contains("case shared\n"));
    assert!(mesh.contains("case removed\n"));
    assert!(mesh.contains("case changed\n"));
    assert!(mesh.contains("case missing\n"));
    assert!(mesh.contains("case unreadable\n"));
    assert!(mesh.contains("case tiny\n"));
    assert!(mesh.contains("case no-mesher\n"));
    assert!(manifest.lines().any(|line| line == "terrain-swap"));
    let swap = std::fs::read_to_string(root.join("terrain-swap.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!swap.contains(banned), "{banned}");
    }
    assert!(swap.len() < 65_536);
    assert_eq!(value(&swap, "format "), "1");
    assert_eq!(value(&swap, "channel "), "harness");
    assert_eq!(value(&swap, "scenario "), "terrain-swap");
    assert_eq!(value(&swap, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&swap, "reads "), "2");
    assert_eq!(value(&swap, "rate_hz "), "11");
    assert_eq!(value(&swap, "physics_rate_hz "), "0");
    assert_eq!(value(&swap, "sleeps_at_swap "), "1");
    assert_eq!(value(&swap, "body_slot_reused "), "1");
    assert_eq!(value(&swap, "field_exact "), "1");
    assert_eq!(value(&swap, "missing_before "), "false");
    assert_eq!(value(&swap, "missing_after "), "false");
    assert_eq!(value(&swap, "rest_awake "), "0");
    assert_eq!(value(&swap, "field_edge "), "257");
    assert_eq!(value(&swap, "field_samples "), "66049");
    assert_eq!(value(&swap, "field_sha ").len(), 64);
    assert!(
        value(&swap, "field_sha ")
            .chars()
            .all(|ch| ch.is_ascii_hexdigit())
    );
    assert!(swap.contains("ray_before hit "));
    assert!(swap.contains("ray_after hit "));
    let swap_beat: usize = value(&swap, "swap_beat ").parse().unwrap();
    let beats: usize = value(&swap, "beats ").parse().unwrap();
    assert!(swap_beat > 0 && beats > 0);
    let beat_lines: Vec<&str> = swap
        .lines()
        .filter(|line| line.starts_with("beat "))
        .collect();
    assert_eq!(beat_lines.len(), beats);
    for (offset, line) in beat_lines.iter().enumerate() {
        assert!(
            line.starts_with(&format!("beat {}", swap_beat + offset)),
            "{line}"
        );
    }
    // P3.14a (Q147): the terrain-lift recording — the oracle scenario
    // (TerrainLiftOracle.cs) on the scene channel: the lift runs inside
    // `SetTerrain`, the two swaps bracket the standing avatar's sample
    // windows, and the window sizes fall from the beats — the fall window
    // starts on the lowering's own beat, so the swap step's fall is on the
    // record.
    assert!(manifest.lines().any(|line| line == "terrain-lift"));
    let lift = std::fs::read_to_string(root.join("terrain-lift.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!lift.contains(banned), "{banned}");
    }
    assert!(lift.len() < 65_536);
    assert_eq!(value(&lift, "format "), "1");
    assert_eq!(value(&lift, "channel "), "scene");
    assert_eq!(value(&lift, "scenario "), "terrain-lift");
    assert_eq!(value(&lift, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&lift, "reads "), "2");
    assert_eq!(value(&lift, "heartbeat "), "1/11");
    assert_eq!(value(&lift, "raise_to "), "41D80000");
    assert_eq!(value(&lift, "lower_to "), "41C80000");
    let lift_swap_beat: usize = value(&lift, "swap_beat ").parse().unwrap();
    let lift_lower_beat: usize = value(&lift, "lower_beat ").parse().unwrap();
    let lift_frames: usize = value(&lift, "frames ").parse().unwrap();
    assert!(lift_lower_beat > lift_swap_beat && lift_frames > lift_lower_beat);
    for key in [
        "stand_before ",
        "flyer_before ",
        "stand_raised ",
        "flyer_raised ",
        "stand_lowered ",
        "stand_after_lower ",
        "flyer_lowered ",
        "flyer_after_lower ",
    ] {
        assert!(lift.contains(key), "{key}");
    }
    let lift_samples: Vec<&str> = lift
        .lines()
        .filter(|line| line.starts_with("lift_sample "))
        .collect();
    let fall_samples: Vec<&str> = lift
        .lines()
        .filter(|line| line.starts_with("fall_sample "))
        .collect();
    assert_eq!(lift_samples.len(), lift_lower_beat - lift_swap_beat - 1);
    assert_eq!(fall_samples.len(), lift_frames - lift_lower_beat);
    for (offset, line) in lift_samples.iter().enumerate() {
        assert!(
            line.starts_with(&format!("lift_sample {}", lift_swap_beat + 1 + offset)),
            "{line}"
        );
    }
    for (offset, line) in fall_samples.iter().enumerate() {
        assert!(
            line.starts_with(&format!("fall_sample {}", lift_lower_beat + offset)),
            "{line}"
        );
    }
    // P3.88 (Q575): the float-on-water recording. The probes are the
    // no-op setter facts the pin measured at runtime, the schedule is the
    // calls the called runs executed, and both geometries carry the
    // measured identity against the control run.
    assert!(manifest.lines().any(|line| line == "float-on-water"));
    let float = std::fs::read_to_string(root.join("float-on-water.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!float.contains(banned), "{banned}");
    }
    assert!(float.len() < 65_536);
    assert_eq!(value(&float, "format "), "1");
    assert_eq!(value(&float, "channel "), "harness");
    assert_eq!(value(&float, "scenario "), "float-on-water");
    assert_eq!(value(&float, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&float, "reads "), "2");
    assert_eq!(value(&float, "rate_hz "), "11");
    assert_eq!(value(&float, "physics_rate_hz "), "0");
    assert_eq!(value(&float, "warmup "), "1");
    assert!(float.contains("source_part SceneObjectPart.cs 3791-3797\n"));
    assert!(float.contains("source_setter PhysicsActor.cs 523\n"));
    assert!(float.contains("source_lsl LSLSystemAPI.cs 12689-12693\n"));
    assert!(float.contains("source_water JoltScene.cs 3691-3695\n"));
    assert!(float.contains("source_water_backend JoltPhysicsBackend.cs 4604-4609\n"));
    assert!(
        float.contains("source_not_ported BSPrim.cs 1113 BSCharacter.cs 630 ODEPrim.cs 3311\n")
    );
    assert_eq!(value(&float, "part_stores "), "none");
    assert_eq!(value(&float, "setter_base "), "1");
    assert_eq!(value(&float, "setter_owner "), "PhysicsActor");
    assert_eq!(value(&float, "setter_get "), "none");
    assert_eq!(value(&float, "calls_made "), "5");
    assert!(float.contains("call setup 1\n"));
    assert!(float.contains("call 10 0\n"));
    assert!(float.contains("call 20 1\n"));
    assert!(float.contains("call 30 2\n"));
    assert!(float.contains("call 45 1\n"));
    let float_beats: usize = value(&float, "beats ").parse().unwrap();
    assert_eq!(float_beats, 66, "6 s at 11 Hz");
    assert!(float.contains("case submerged\n"));
    assert!(float.contains("case above\n"));
    let waters: Vec<&str> = float
        .lines()
        .filter_map(|line| line.strip_prefix("water "))
        .collect();
    assert_eq!(waters.len(), 2, "one water level per geometry");
    assert_eq!(waters[0], "41D80000", "the submerged water is 27 m");
    assert_eq!(
        waters[1], "41AC0000",
        "the not-submerged water is the P3.2e 21.5 m"
    );
    assert_eq!(
        float.lines().filter(|line| *line == "identical 1").count(),
        2,
        "both geometries measured identity"
    );
    assert_eq!(
        float.lines().filter(|line| *line == "slept 1").count(),
        2,
        "both boxes slept"
    );
    let float_beat_lines: Vec<&str> = float
        .lines()
        .filter(|line| line.starts_with("beat "))
        .collect();
    assert_eq!(float_beat_lines.len(), float_beats * 2, "two traces");
    for (offset, line) in float_beat_lines.iter().enumerate() {
        assert!(
            line.starts_with(&format!("beat {}", offset % float_beats)),
            "{line}"
        );
    }
    let targets = std::fs::read_to_string(root.join("targets.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!targets.contains(banned), "{banned}");
    }
    assert!(targets.len() < 65_536);
    assert_eq!(value(&targets, "format "), "1");
    assert_eq!(value(&targets, "channel "), "harness");
    assert_eq!(value(&targets, "scenario "), "targets");
    assert_eq!(value(&targets, "collision_steps "), "6");
    assert!(targets.contains("terrain not_off_grid\n"));
    assert!(targets.contains("vehicle not_used\n"));
    assert!(targets.contains("native stepped\n"));
    assert!(targets.contains("phase cancel steps 1\n"));
    assert!(targets.contains("phase mode SecondLife steps 2\n"));
    assert!(targets.contains("phase spin 00000000 00000000 3F800000 steps 3\n"));
    assert!(targets.contains("phase move 43020000 43000000 42200000 tau 3E4CCCCD steps 90\n"));
    assert_eq!(value(&targets, "water "), "41A00000");
    assert_eq!(value(&targets, "phases "), "20");
    assert!(targets.contains("phase hover 40000000 tau 3F000000 repel 0 water 41F00000 steps 2\n"));
    assert_eq!(value(&targets, "samples "), "121");
    // The grab recording: two airborne drags through core's own grab handler.
    let grab = std::fs::read_to_string(root.join("grab.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!grab.contains(banned), "{banned}");
    }
    assert!(grab.len() < 131_072);
    assert_eq!(value(&grab, "format "), "1");
    assert_eq!(value(&grab, "channel "), "harness");
    assert_eq!(value(&grab, "scenario "), "grab");
    assert_eq!(value(&grab, "baseline "), "det-886e0886-linux-x64");
    // The row's own citations: the Grabbed setter and core's grab handlers.
    assert!(grab.contains("source JoltPrim.cs 1827-1858\n"));
    assert!(grab.contains("source SceneObjectGroup.cs 4816-4874\n"));
    assert!(grab.contains("source SceneObjectGroup.cs 5010-5041\n"));
    assert!(grab.contains("source Scene.PacketHandlers.cs 400-430\n"));
    assert_eq!(value(&grab, "heartbeat "), "3DBA2E8C");
    assert_eq!(value(&grab, "collision_steps "), "6");
    assert_eq!(value(&grab, "script_gravity "), "3F800000");
    assert!(grab.contains("terrain not_off_grid\n"));
    assert!(grab.contains("vehicle not_used\n"));
    assert!(grab.contains("native stepped\n"));
    assert_eq!(value(&grab, "runs "), "2");
    let grab_count = |exact: &str| grab.lines().filter(|line| *line == exact).count();
    let grab_prefix = |prefix: &str| grab.lines().filter(|line| line.starts_with(prefix)).count();
    assert_eq!(grab_prefix("run "), 2);
    // Both runs: six falling steps, twenty-two dragged, the release, ten coast.
    assert_eq!(grab_count("phase fall steps 6"), 2);
    assert_eq!(grab_count("phase drag steps 22"), 2);
    assert_eq!(grab_count("phase release steps 1"), 2);
    assert_eq!(grab_count("phase coast steps 10"), 2);
    assert_eq!(grab_prefix("beat "), 78);
    assert_eq!(grab_prefix("sample "), 78);
    assert_eq!(grab_prefix("anchor "), 2);
    assert_eq!(grab_count("updates 61"), 2);
    // The eleven beats from the release on carry the run's full update count.
    assert_eq!(
        grab.lines()
            .filter(|line| line.starts_with("beat ") && line.ends_with("updates 61"))
            .count(),
        22
    );
    // StartGrab's one Grabbed set per run, on the first dragged beat; the
    // twenty-two dragged samples of each run carry the live plan's grab flag.
    assert_eq!(
        grab.lines()
            .filter(|line| line.starts_with("beat ") && line.ends_with("grab 1"))
            .count(),
        2
    );
    assert_eq!(grab_count("grab 1"), 44);
    let envelope = std::fs::read_to_string(root.join("analytic-envelope.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!envelope.contains(banned), "{banned}");
    }
    assert_eq!(value(&envelope, "format "), "1");
    assert_eq!(value(&envelope, "channel "), "harness");
    assert_eq!(value(&envelope, "scenario "), "analytic-envelope");
    assert_eq!(value(&envelope, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&envelope, "mass "), "JoltPrim.Mass");
    assert_eq!(value(&envelope, "mass_source "), "JoltPrim.cs 1228-1236");
    assert_eq!(value(&envelope, "mass_read "), "MassReadoutTests.cs 78-82");
    assert_eq!(value(&envelope, "ray "), "JoltScene.RaycastWorld");
    assert_eq!(value(&envelope, "ray_source "), "JoltScene.cs 2274-2280");
    assert_eq!(value(&envelope, "extent "), "PhysicsActor.Size");
    assert_eq!(value(&envelope, "rate_hz "), "11");
    assert_eq!(value(&envelope, "physics_rate_hz "), "0");
    assert_eq!(value(&envelope, "samples "), "3");
    assert_eq!(value(&envelope, "flight_steps "), "2");
    assert_eq!(value(&envelope, "collision_steps "), "6");
    assert!(envelope.contains("flight box-dynamic step 1 "));
    assert!(envelope.contains("flight box-dynamic step 2 "));
    assert!(envelope.contains("flight sphere-dynamic step 2 "));
    assert!(envelope.contains("flight cylinder-dynamic step 2 "));
    assert_eq!(value(&envelope, "reads "), "2");
    assert_eq!(
        line_after(&envelope, "shape box-static "),
        "physical 0 local 4101 pos 42800000 42800000 42340000 size 3F800000 3F800000 3F800000 mass 41200000"
    );
    assert_eq!(
        line_after(&envelope, "shape box-dynamic "),
        "physical 1 local 4102 pos 42A00000 42A00000 42340000 size 3F800000 3F800000 3F800000 mass 41200000"
    );
    assert_eq!(
        line_after(&envelope, "shape sphere-static "),
        "physical 0 local 4103 pos 42C00000 42C00000 42340000 size 40000000 40000000 40000000 mass 42278D36"
    );
    assert_eq!(
        line_after(&envelope, "shape sphere-dynamic "),
        "physical 1 local 4104 pos 42E00000 42E00000 42340000 size 40000000 40000000 40000000 mass 42278D36"
    );
    assert_eq!(
        line_after(&envelope, "shape cylinder-static "),
        "physical 0 local 4105 pos 43000000 42400000 42340000 size 3F800000 3F800000 40000000 mass 417B53D2"
    );
    assert_eq!(
        line_after(&envelope, "shape cylinder-dynamic "),
        "physical 1 local 4106 pos 43100000 42400000 42340000 size 3F800000 3F800000 40000000 mass 417B53D2"
    );
    assert!(line_after(&envelope, "ray box-static ").contains(
        "heartbeats 1 start 426C0000 42800000 42340000 dir 3F800000 00000000 00000000 length 41200000 hits 1 consumer 4101 pos 427E0000 42800000 42340000 normal BF800000 00000000 00000000 depth 40900000"
    ));
    assert!(line_after(&envelope, "ray sphere-static ").contains(
        "heartbeats 1 start 42B60000 42C00000 42340000 dir 3F800000 00000000 00000000 length 41200000 hits 1 consumer 4103 pos 42BE0000 42C00000 42340000 normal BF800000 00000000 00000000 depth 40800000"
    ));
    assert!(line_after(&envelope, "ray cylinder-static ").contains(
        "heartbeats 1 start 42F60000 42400000 42340000 dir 3F800000 00000000 00000000 length 41200000 hits 1 consumer 4105 pos 42FF0000 42400000 42340000 normal BF800000 00000000 00000000 depth 40900000"
    ));

    // The P3.50 materials channel: the four live setters, the preset tables
    // and the sleep-and-wake cases (MaterialsOracle.cs).
    assert!(manifest.lines().any(|line| line == "materials"));
    let live = std::fs::read_to_string(root.join("materials.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!live.contains(banned), "{banned}");
    }
    assert_eq!(value(&live, "format "), "1");
    assert_eq!(value(&live, "channel "), "harness");
    assert_eq!(value(&live, "scenario "), "materials");
    assert_eq!(value(&live, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&live, "physics_rate_hz "), "0");
    assert_eq!(value(&live, "reads "), "2");
    assert!(live.contains("source_setters JoltPrim.cs 1292-1311\n"));
    assert!(live.contains("source_material JoltPrim.cs 1382-1432\n"));
    assert!(live.contains("source_wake JoltScene.cs 3434-3465\n"));
    for prefix in [
        "prim slab local ",
        "prim lchild local ",
        "init slab local ",
        "init lroot local ",
        "preset inworldz 0 ",
        "preset secondlife 7 ",
        "preset restore 0 ",
        "preset ignore 8 ",
        "preset ignore -1 ",
        "preset clamp friction ",
        "preset clamp restitution ",
        "preset pair ",
        "preset reject friction ",
        "preset reject restitution ",
        "preset density ",
        "preset reject density ",
        "slab density ",
        "preset grav ",
        "preset reject grav ",
        "lchild grav ",
        "weld lroot ",
        "nowake weight density ",
        "nowake modulus grav ",
        "wake slab friction ",
        "nowake slab2 friction ",
        "child preset 6 ",
        "weight density ",
        "modulus grav ",
        "linkset density ",
        "linkset rebuilt ",
    ] {
        // Per line, not `contains` on the whole text: the `nowake` rows carry
        // `weight density ` and `modulus grav ` inside them, so a substring
        // check would pass with either standalone row missing.
        assert!(
            live.lines().any(|line| line.starts_with(prefix)),
            "{prefix}"
        );
    }
    // The sleep beat is measured, and the wake reads follow it.
    let sleep: usize = value(&live, "sleep_index ")
        .trim()
        .parse()
        .expect("sleep_index");
    assert!((1..=77).contains(&sleep));
    assert_eq!(
        value(&live, "beats "),
        format!("0 1 {} {} {}", sleep, sleep + 1, sleep + 2)
    );

    // The P3.17b ray budget channel (RayBudgetsOracle.cs): three runs of the
    // pinned entry points on a clock the recording drives, and for every cast its
    // status, its hits, the ticks it charged and the whole counter set after it.
    assert!(manifest.lines().any(|line| line == "ray-budgets"));
    let budgets = std::fs::read_to_string(root.join("ray-budgets.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!budgets.contains(banned), "{banned}");
    }
    assert_eq!(value(&budgets, "format "), "1");
    assert_eq!(value(&budgets, "scenario "), "ray-budgets");
    assert_eq!(value(&budgets, "baseline "), "det-886e0886-linux-x64");
    // The provenance line, pinned as every other scenario's is: the pin's entry
    // points, the clip and the collector the budget spends.
    assert_eq!(
        value(&budgets, "source "),
        "JoltScene.cs 2241-2337 2411-2413 2415-2453 2461-2481 \
         JoltPhysicsBackend.RayCasts.cs 44-171 173-385 RayCastTimeExceededException.cs 18-29"
    );
    // The clock the recording drives, and the clip its cases pin: the step is what
    // a reading costs, the frequency what a tick is worth, and the margin and the
    // two heights are JoltScene.cs 2411-2413.
    assert_eq!(value(&budgets, "clock "), "step 250 frequency 1000000");
    assert_eq!(value(&budgets, "clip "), "margin 8 min_z -128 max_z 10000");
    assert_eq!(value(&budgets, "terrain "), "41C80000");
    let count = |prefix: &str| {
        budgets
            .lines()
            .filter(|line| line.starts_with(prefix))
            .count()
    };
    // Eight shapes and eighteen casts in the default run, three shapes with five
    // and four casts in the two spent-budget runs; a counters line after every
    // cast and one per run.
    assert_eq!(count("run "), 3);
    assert_eq!(count("shape "), 14);
    assert_eq!(count("cast "), 27);
    assert_eq!(count("counters "), 30);
    for name in ["default", "script-spent", "simulator-spent"] {
        assert!(budgets.contains(&format!("run {name} ")), "{name}");
    }
    // Every ending the row names is in it: a cast that ran, one the budget
    // refused, one cut short at its deadline, and one the module answered before
    // the backend ever saw.
    for status in [
        " status ok ",
        " status refused ",
        " status cutshort ",
        " status nocast ",
    ] {
        assert!(budgets.contains(status), "{status}");
    }
    // The pin's two messages (RayCastTimeExceededException.cs 22-27), and only
    // those two: the four-argument entry throws, the five-argument one does not.
    assert!(budgets.contains(
        "message \"ray cast refused: the region has spent its ray cast time for this frame\""
    ));
    assert!(budgets.contains(
        "message \"ray cast cut short: it ran past the region's ray cast time or the hits one cast may test\""
    ));
    assert_eq!(
        budgets.matches(" message \"").count(),
        3,
        "only the thrown casts carry one"
    );
    // Both budgets are drawn apart, and each run is read on its own: the run whose
    // script budget is spent cuts its script casts short and then refuses them
    // while the five-argument entry still answers, and the mirror run does the
    // other way round.
    let between = |from: &str, to: Option<&str>| {
        let start = budgets.find(from).unwrap_or_else(|| panic!("{from}"));
        let end = match to {
            Some(next) => budgets[start..].find(next).map(|at| start + at),
            None => None,
        };
        budgets[start..end.unwrap_or(budgets.len())].to_owned()
    };
    let script_spent = between("run script-spent ", Some("run simulator-spent "));
    assert!(
        script_spent.contains("cast script-first entry script"),
        "the cast is there"
    );
    assert!(
        script_spent.contains("status cutshort hits 0 charged 500"),
        "cut short first"
    );
    assert!(
        script_spent.contains("status refused hits 0 charged 0 moved 0"),
        "then refused"
    );
    assert!(
        script_spent.contains("cast filtered-first entry filtered origin 41200000 43000000 41D00000 dir 3F800000 00000000 00000000 len 43960000 count 16 flags 401E status ok hits 3"),
        "the simulator's budget still answers while the script's is spent"
    );
    let sim_spent = between("run simulator-spent ", None);
    assert!(
        sim_spent.contains("status cutshort hits 0 charged 500"),
        "cut short first"
    );
    assert!(
        sim_spent.contains("status refused hits 0 charged 0 moved 0"),
        "then refused"
    );
    assert!(
        sim_spent.contains("cast script-first entry script origin 41200000 43000000 41D00000 dir 3F800000 00000000 00000000 len 43960000 count 16 flags 0000 status ok hits 3"),
        "the script's budget still answers while the simulator's is spent"
    );

    assert!(manifest.lines().any(|line| line == "inertia"));
    let inertia = std::fs::read_to_string(root.join("inertia.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!inertia.contains(banned), "{banned}");
    }
    assert_eq!(value(&inertia, "format "), "1");
    assert_eq!(value(&inertia, "channel "), "harness");
    assert_eq!(value(&inertia, "scenario "), "inertia");
    assert_eq!(value(&inertia, "baseline "), "det-886e0886-linux-x64");
    // What the run executed: the actor's base get and set, the lone body's
    // mass and centre, and the push-path torque. The line numbers are the
    // Pin9 checkout the recorder builds.
    assert!(inertia.contains("source_actor PhysicsActor.cs 631-645\n"));
    assert!(inertia.contains("source_mass JoltPrim.cs 1228-1236\n"));
    assert!(inertia.contains("source_com JoltPrim.cs 1453-1500\n"));
    assert!(inertia.contains("source_torque JoltPrim.cs 2199-2209\n"));
    assert_eq!(value(&inertia, "rate_hz "), "11");
    assert_eq!(value(&inertia, "physics_rate_hz "), "0");
    assert_eq!(value(&inertia, "samples "), "11");
    assert_eq!(value(&inertia, "beats "), "0 1 2 9");
    assert_eq!(value(&inertia, "collision_steps "), "6");
    assert_eq!(value(&inertia, "reads "), "2");
    // The rate-0 channel's scene defaults, as the falling recording carries.
    assert_eq!(value(&inertia, "linear_damping "), "3CA3D70A");
    assert_eq!(value(&inertia, "heartbeat "), "3DBA2E8C");
    // Two bodies on four beats and the actor's base get at beats 0 and 9.
    let count = |prefix: &str| {
        inertia
            .lines()
            .filter(|line| line.starts_with(prefix))
            .count()
    };
    assert_eq!(count("state "), 8);
    assert_eq!(count("inertia-get "), 4);
    // Every state line and every get carries the creation mass on both bodies:
    // the stored override never reached the body, and the get answers the
    // actor's base data, not the override.
    let created = value(&inertia, "created_mass ").trim();
    for line in inertia.lines().filter(|line| line.starts_with("state ")) {
        let w: Vec<_> = line.split_whitespace().collect();
        assert_eq!(w[7], created, "{line}");
    }
    for line in inertia
        .lines()
        .filter(|line| line.starts_with("inertia-get "))
    {
        let w: Vec<_> = line.split_whitespace().collect();
        assert_eq!(w[5], created, "{line}");
        // The centre, the inertia and the aux rotation of the base get, by
        // word: the label words between them are not zeros.
        for &word in [7, 8, 9, 11, 12, 13, 15, 16, 17, 18].iter() {
            assert_eq!(w[word], "00000000", "{line}");
        }
    }
    // The override the recording stored matches no body field, and the impulse
    // is on the line the replay reads.
    let over: Vec<_> = value(&inertia, "override mass ")
        .split_whitespace()
        .collect();
    assert_eq!(
        over.len(),
        14,
        "mass, center 3, inertia 3, rot 4 and the labels"
    );
    assert_ne!(
        over[0], created,
        "the override mass differs from the creation mass"
    );
    let torque: Vec<_> = value(&inertia, "torque beat 1 vec ")
        .split_whitespace()
        .collect();
    assert_eq!(torque.len(), 3);

    // The P3.51 shape-type channel: PRIM_PHYSICS_SHAPE_TYPE through the scene
    // setter in a real group (ShapeTypeOracle.cs). The recording's shape is
    // fixed: two parts, one lone re-cook, two welded re-cooks, one child
    // removal and re-add, one link, three answered camera rounds.
    assert!(manifest.lines().any(|line| line == "shape-type"));
    let shape = std::fs::read_to_string(root.join("shape-type.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!shape.contains(banned), "{banned}");
    }
    assert_eq!(value(&shape, "format "), "1");
    assert_eq!(value(&shape, "scenario "), "shape-type");
    assert_eq!(value(&shape, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&shape, "terrain "), "41C80000");
    assert_eq!(value(&shape, "rate_hz "), "11");
    assert_eq!(value(&shape, "physics_rate_hz "), "0");
    assert_eq!(value(&shape, "heartbeats "), "12");
    assert_eq!(
        value(&shape, "heartbeat ").trim(),
        format!("{:08X}", ((1.0 / 11.0) as f32).to_bits()),
        "the pin's heartbeat, 1/11 s"
    );
    // The C# lines each delivery follows, at the pin.
    assert!(shape.contains(
        "source setter SceneObjectPart.cs 1857-1866 1929-1976 2335-2367 5039-5157 5166-5182\n"
    ));
    assert!(shape.contains(
        "source prim JoltPrim.cs 246-277 369-370 410-425 497-511 962-985 986-1020 1223-1241 1346-1352 1784-1819 2044-2056 2070-2131 2240-2257\n"
    ));
    assert!(shape.contains("source scene JoltScene.cs 215-217 1134-1183 2681-2741 2752-2811\n"));
    assert!(shape.contains("source enum ExtraPhysicsData.cs 30-38\n"));
    let count = |prefix: &str| {
        shape
            .lines()
            .filter(|line| line.starts_with(prefix))
            .count()
    };
    // Two parts placed, one each of the Setup cook facts, the link, the three
    // re-cooks, the child's removal and re-add, and the three rounds with
    // their two rays and replies each.
    assert_eq!(count("shape "), 2);
    assert_eq!(count("mass "), 2);
    assert_eq!(count("link "), 1);
    assert_eq!(count("recok "), 3);
    assert_eq!(count("none "), 1);
    assert_eq!(count("gone "), 1);
    assert_eq!(count("readded "), 1);
    assert_eq!(count("round "), 3);
    assert_eq!(count("ray "), 6);
    assert_eq!(count("reply "), 6);
    // The lone re-cook keeps its body; the two welded ones do not, and the
    // child's re-add is a new body.
    assert!(shape.contains("recok 1 7601 from 2 to 0 linked 0 same_body 1 "));
    assert!(shape.contains("recok 8 7601 from 0 to 2 linked 1 same_body 0 "));
    assert!(shape.contains("recok 10 7601 from 2 to 0 linked 1 same_body 0 "));
    assert!(shape.contains("gone 4 7602 in_scene 0"));
    assert!(shape.contains("readded 6 7602 7601 new_body 1 "));
    // The gone ray misses: the terrain stays out of the camera filter, so the
    // reply is the all-zero miss the camera-cast recording answers with.
    assert!(shape.contains("reply gone hit 0 pos 00000000 00000000 00000000 id 0 "));
    // The state lines at the settled beats: nine of the twelve, every part
    // the scene holds at its beat, none at the mid-drain beats 4, 8 and 10.
    // The counts are ten lines — beat 2 records the lone pair and the linked
    // pair, the deferral as numbers.
    assert_eq!(count("state "), 19);
    assert_eq!(count("counts "), 10);
    assert!(!shape.contains("state 4 "));
    assert!(!shape.contains("state 8 "));
    assert!(!shape.contains("state 10 "));

    // P3.46 (Q127): the script-force recording. The six cases tell the two
    // application paths apart — a region-axes force or torque rides the
    // engine's accumulated force and attaches no provider, a local one rides
    // the body's step provider — plus the clear's detach and the recreate's
    // freeze and re-attach, and the two cap paths equilibrate at different
    // velocities. The replay test in `native.rs` reads the beats; this pins the
    // file the oracle dropped.
    assert!(manifest.lines().any(|line| line == "script-force"));
    let script = std::fs::read_to_string(root.join("script-force.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!script.contains(banned), "{banned}");
    }
    assert!(script.len() < 65_536);
    assert_eq!(value(&script, "format "), "1");
    assert_eq!(value(&script, "channel "), "harness");
    assert_eq!(value(&script, "scenario "), "script-force");
    assert_eq!(value(&script, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(value(&script, "reads "), "2");
    assert_eq!(value(&script, "rate_hz "), "11");
    assert_eq!(value(&script, "physics_rate_hz "), "0");
    assert_eq!(value(&script, "warmup "), "1");
    assert_eq!(value(&script, "collision_steps "), "6");
    assert_eq!(
        value(&script, "heartbeat ").trim(),
        format!("{:08X}", ((1.0 / 11.0) as f32).to_bits()),
        "the pin's heartbeat, 1/11 s"
    );
    assert_eq!(value(&script, "gravity_z "), "C11CE80A");
    assert_eq!(value(&script, "ground_z "), "41C80000");
    assert_eq!(value(&script, "water "), "41A00000");
    // The engine's speed caps, as the pin's `BodyMaxLinearSpeed` and
    // `BodyMaxAngularSpeed`: the world cap path saturates at the first and the
    // provider cap path at the second's share of the impulse.
    assert_eq!(value(&script, "cap_linear "), "43FA0000");
    assert_eq!(value(&script, "cap_angular "), "423C7EDD");
    // The box: the 0.5 m extent the harness places, its mass and inertia
    // diagonal, and the material the dynamic body is created with.
    assert_eq!(value(&script, "size "), "3F000000 3F000000 3F000000");
    assert_eq!(value(&script, "mass "), "3FA00000");
    assert_eq!(value(&script, "box_inertia "), "3D555555 3D555555 3D555555");
    assert_eq!(value(&script, "density "), "447A0000");
    // The C# lines each step of the path follows, at the pin.
    assert!(script.contains("source_provider ScriptForceStepProvider.cs 51-149\n"));
    assert!(script.contains("source_setters JoltPrim.cs 1611-1674\n"));
    assert!(script.contains("source_step JoltPrim.cs 1698-1745\n"));
    assert!(script.contains("source_limits JoltPrim.cs 1752-1775\n"));
    assert!(script.contains("source_scene JoltScene.cs 2574-2601\n"));
    assert!(script.contains("source_simulate JoltScene.cs 2818-2822\n"));
    assert!(script.contains("source_orientation JoltPrim.cs 210-216\n"));
    assert!(script.contains("source_recreate JoltPrim.cs 1168-1218\n"));
    assert!(script.contains("source_drain JoltPrim.cs 678-730\n"));
    assert!(script.contains("source_inertia JoltPhysicsBackend.cs 2546-2571\n"));
    assert!(script.contains(
        "source_provider_mech JoltPhysicsBackend.StepProviders.cs 85-105 151-155 194-223\n"
    ));
    assert!(script.contains("source_actor PhysicsActor.cs 581-588\n"));
    // The six cases, each its own block.
    for case in [
        "world",
        "local",
        "clear",
        "recreate",
        "cap-world",
        "cap-local",
    ] {
        assert!(script.contains(&format!("case {case}\n")), "{case}");
    }
    // The plans: the region-axes pair at beat 4, the same vectors local at beat
    // 4, the local pair at beat 2 with the clear at beat 10 and with the two
    // toggles, and the absurd 1e6 pair at beat 2 in both frames.
    assert!(script.contains("cmd 4 force 41C80000 00000000 00000000 local 0\n"));
    assert!(script.contains("cmd 4 torque 00000000 00000000 3E800000 local 0\n"));
    assert!(script.contains("cmd 4 force 41C80000 00000000 00000000 local 1\n"));
    assert!(script.contains("cmd 4 torque 00000000 00000000 3E800000 local 1\n"));
    assert!(script.contains("cmd 2 force 41C80000 00000000 00000000 local 1\n"));
    assert!(script.contains("cmd 10 clear\n"));
    assert!(script.contains("cmd 8 physical 0\n"));
    assert!(script.contains("cmd 10 physical 1\n"));
    assert!(script.contains("cmd 2 force 00000000 00000000 49742400 local 0\n"));
    assert!(script.contains("cmd 2 torque 00000000 00000000 49742400 local 0\n"));
    assert!(script.contains("cmd 2 force 00000000 00000000 49742400 local 1\n"));
    assert!(script.contains("cmd 2 torque 00000000 00000000 49742400 local 1\n"));
    // The beats each case ran: fourteen for the four flight cases, twelve for
    // the two cap cases whose climb leaves the region sooner, eighty lines in
    // all.
    let beats: Vec<&str> = script
        .lines()
        .filter(|line| line.starts_with("beats "))
        .collect();
    assert_eq!(
        beats,
        vec![
            "beats 14", "beats 14", "beats 14", "beats 14", "beats 12", "beats 12"
        ]
    );
    let beat_lines: Vec<&str> = script
        .lines()
        .filter(|line| line.starts_with("beat "))
        .collect();
    assert_eq!(beat_lines.len(), 80, "14×4 + 12×2 beat lines");
    // The recreate's two toggles take two new bodies: the handle steps
    // 16777217 → 33554433 → 50331649, generations the handle table never
    // reuses, while the other cases keep the body they were placed with.
    assert!(script.contains("handle=16777217"));
    assert!(script.contains("handle=33554433"));
    assert!(script.contains("handle=50331649"));

    // Q471's cast-ray terrain capture (CastRayTerrainOracle.cs): the pin's own
    // JoltScene answers the recording's default ray over the flat 20 m map, and
    // the three terrain-hit bit groups the script-oracle stand-in scripts come
    // from this file. The structure the replay
    // (tests/cast_terrain_bits.rs) reads: the pin-side source line, the layer
    // mask the pin's ToQueryFilter answers for the default flags, the asked
    // count, and the case, cast and hit lines.
    assert!(manifest.lines().any(|line| line == "cast-ray-terrain"));
    let cast_terrain = std::fs::read_to_string(root.join("cast-ray-terrain.txt")).unwrap();
    for banned in ["/home/", "/mnt/", "/tmp/"] {
        assert!(!cast_terrain.contains(banned), "{banned}");
    }
    assert_eq!(value(&cast_terrain, "format "), "1");
    assert_eq!(value(&cast_terrain, "scenario "), "cast-ray-terrain");
    assert_eq!(value(&cast_terrain, "baseline "), "det-886e0886-linux-x64");
    assert_eq!(
        value(&cast_terrain, "source "),
        "LSLSystemAPI.cs 17584-17585 17598-17623 17631-17651 JoltScene.cs \
         2283-2284 2359 2415-2453 2461-2481 2485-2494"
    );
    assert_eq!(
        value(&cast_terrain, "backend "),
        "JoltPhysicsBackend.RayCasts.cs 222-341"
    );
    // Terrain | Static | Dynamic | Avatar (1 | 2 | 4 | 8): the default-options
    // walk's layers. BackFaceCull maps to no layer, and the water has no body.
    assert_eq!(value(&cast_terrain, "filter_bits "), "15");
    assert_eq!(value(&cast_terrain, "hit_count "), "2");
    assert_eq!(value(&cast_terrain, "terrain "), "41A00000");
    // The harness's sampled actor: the scene's one body, static, 96 m off the
    // ray's column and never cast at (Harness.Read reads r.Actor).
    assert!(cast_terrain.contains(
        "shape 7490 size 3F800000 3F800000 3F800000 pos 42000000 42000000 41A80000 physical 0\n"
    ));
    // The recording's main ray: (128, 128, 52) down to (128, 128, 20).
    assert!(
        cast_terrain.contains(
            "case main start 43000000 43000000 42500000 end 43000000 43000000 41A00000\n"
        )
    );
    assert!(cast_terrain.contains("cast main origin 43000000 43000000 42500000 dir 00000000 00000000 BF800000 len 42000000 count 2\n"));
    assert!(cast_terrain.contains("hit main id 0 pos "));
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
}

fn value<'a>(text: &'a str, key: &str) -> &'a str {
    text.lines()
        .find_map(|line| line.strip_prefix(key))
        .unwrap_or_else(|| panic!("missing {key}"))
}

fn line_after<'a>(text: &'a str, key: &str) -> &'a str {
    value(text, key)
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut out, byte| {
            out.push_str(&format!("{byte:02X}"));
            out
        })
}

fn one_number_later(original: &str, mutated: &str, key: &str) {
    let (start, end) = number_at(original, key);
    let (changed_start, changed_end) = number_at(mutated, key);
    assert_eq!(&original[..start], &mutated[..changed_start]);
    assert_eq!(&original[end..], &mutated[changed_end..]);
    let value: i128 = original[start..end].parse().unwrap();
    let changed: i128 = mutated[changed_start..changed_end].parse().unwrap();
    assert_eq!(changed, value + 1);
}

fn number_at(text: &str, key: &str) -> (usize, usize) {
    let start = text.find(key).unwrap() + key.len();
    let end = start
        + text[start..]
            .chars()
            .take_while(|ch| ch.is_ascii_digit())
            .count();
    assert!(end > start, "{key}");
    (start, end)
}

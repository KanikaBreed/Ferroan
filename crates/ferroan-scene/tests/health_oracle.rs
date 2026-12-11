// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! P5.82's damage recording replayed (Q572).
//!
//! `fixtures/script-oracle/damage.txt` is recorded from the pinned `ScenePresence`
//! by `tools/script-oracle/Sets/Damage.cs`; that file's header says what every line
//! is and what the recording does not hold. This test reads it and puts the same
//! inputs through `ferroan_scene::health`, comparing bit for bit: the fresh
//! presence's state, the heal-rate clamps, both heal-tick sections, every branch of
//! the collision damage batch, every door case and `setHealthWithUpdate`.
//!
//! Floats are compared as bits, not with `==`, so a `-0` against a `0` fails — the
//! heal-rate recording has exactly that case, and the pin's `<= 0` test is what
//! makes it a positive zero. The recording is written with `"R"`, which round-trips
//! an `f32`, so a bit-exact comparison is the honest one.
//!
//! The frame time is the recording's, 0.0908, and not Ferroan's `FRAME_TIME`: the
//! harness builds its scene through `SceneHelpers.SetupScene()`'s no-arg overload,
//! which never reads `[Startup] FrameTime`, so the pin ran at the `Scene.cs` 864
//! constructor default. The per-frame heal value is linear in that constant, so the
//! arithmetic is compared like for like and the constant itself is a separate fact
//! (`docs/found/Q572.md`).
//!
//! What this test cannot compare, and why, is in that found entry: the 500 ms
//! bounded wait and the script-thread skip (`PhloxEngine.cs` 1857, 1877, 1888),
//! which need an attachment and a script event bus Ferroan does not have yet. The
//! delivery here posts nothing, so the door waits for nothing, as the pin's own
//! null-handler case does (`EventManager.cs` 2515).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_scene::health::{
    AvatarHealth, Contact, ContactPart, DamageBatch, DamageEntry, DamageListener, DamageOutcome,
    DamagePosted, Door, apply_damage, collision_damage, set_health_with_update,
};
use std::sync::Mutex;
use uuid::Uuid;

const RECORDING: &str = include_str!("../../../fixtures/script-oracle/damage.txt");

/// The set's pinned source UUID. The recording writes `-` for a prim-sourced
/// entry, because the helper that builds a collision prim gives the part a random
/// UUID, so the source is the one value here the replay supplies itself.
const SOURCE: Uuid = Uuid::from_u128(0x5731_0000_0000_0000_0000_0000_0000_0000);
/// The agent the replay's door calls name. The recording's `kill` line carries the
/// presence the pin used, which is the C# set's own; the killer id beside it is the
/// value compared.
const AGENT: Uuid = Uuid::from_u128(0x5733_0000_0000_0000_0000_0000_0000_0000);

// ── The recording ──────────────────────────────────────────────────────────────

enum Item {
    Key(String),
    /// The section the case was recorded under, its name and its lines. Two
    /// sections name a case the same (`invulnerable`, `god-viewer`), so the lookup
    /// is scoped.
    Case(String, String, Vec<String>),
}

fn recording() -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    let mut section = String::new();
    for line in RECORDING.lines() {
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix("section ") {
            section = name.to_owned();
            out.push(Item::Key(line.to_owned()));
        } else if line.starts_with("pin ") || line.starts_with("engine ") {
            out.push(Item::Key(line.to_owned()));
        } else if let Some(name) = line.strip_prefix("case ") {
            out.push(Item::Case(section.clone(), name.to_owned(), Vec::new()));
        } else if let Some(Item::Case(_, _, lines)) = out.last_mut() {
            lines.push(line.to_owned());
        } else {
            out.push(Item::Key(line.to_owned()));
        }
    }
    out
}

fn key<'a>(items: &'a [Item], prefix: &str) -> Option<&'a str> {
    items.iter().find_map(|item| match item {
        Item::Key(line) if line.starts_with(prefix) => Some(line[prefix.len()..].trim()),
        _ => None,
    })
}

fn case<'a>(items: &'a [Item], section: &str, name: &str) -> &'a [String] {
    items
        .iter()
        .find_map(|item| match item {
            Item::Case(found_section, found, lines)
                if found_section == section && found == name =>
            {
                Some(lines.as_slice())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("the recording has no {section}/{name} case"))
}

fn has_case(items: &[Item], section: &str, name: &str) -> bool {
    items.iter().any(|item| {
        matches!(item, Item::Case(found_section, found, _)
            if found_section == section && found == name)
    })
}

/// Every case of one section, in order.
fn cases_in<'a>(items: &'a [Item], section: &str) -> Vec<(&'a str, &'a [String])> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Case(found_section, name, lines) if found_section == section => {
                Some((name.as_str(), lines.as_slice()))
            }
            _ => None,
        })
        .collect()
}

fn field<'a>(lines: &'a [String], name: &str) -> Option<&'a str> {
    lines
        .iter()
        .find_map(|line| line.strip_prefix(name).map(str::trim))
}

fn fields<'a>(lines: &'a [String], name: &str) -> Vec<&'a str> {
    lines
        .iter()
        .filter_map(|line| line.strip_prefix(name).map(str::trim))
        .collect()
}

fn number(text: &str) -> f32 {
    text.parse()
        .unwrap_or_else(|error| panic!("{text:?} is not a float: {error}"))
}

fn same(want: f32, got: f32, what: &str) {
    assert_eq!(
        want.to_bits(),
        got.to_bits(),
        "{what}: the pin says {want:?}, Ferroan says {got:?}"
    );
}

/// One entry as the recording writes it: source, owner, local id, original, amount,
/// type. The source is `None` where the recording writes `-`.
struct Entry {
    source: Option<Uuid>,
    owner: Uuid,
    local_id: u32,
    original: f32,
    amount: f32,
    kind: i32,
}

fn entries(text: &str) -> Vec<Entry> {
    if text == "empty" {
        return Vec::new();
    }
    text.split(';')
        .map(|one| {
            let found: Vec<&str> = one.split_whitespace().collect();
            assert_eq!(found.len(), 6, "the entry {one:?} does not have six fields");
            Entry {
                source: (found[0] != "-")
                    .then(|| Uuid::parse_str(found[0]).expect("a UUID the recording wrote")),
                owner: Uuid::parse_str(found[1]).expect("a UUID the recording wrote"),
                local_id: found[2].parse().expect("a local id the recording wrote"),
                original: number(found[3]),
                amount: number(found[4]),
                kind: found[5].parse().expect("a damage type the recording wrote"),
            }
        })
        .collect()
}

fn owned(entry: &Entry) -> DamageEntry {
    DamageEntry {
        source_object: entry.source.unwrap_or(SOURCE),
        source_owner: entry.owner,
        source_local_id: entry.local_id,
        original_damage: entry.original,
        amount: entry.amount,
        damage_type: entry.kind,
    }
}

fn same_entry(want: &Entry, got: &DamageEntry, what: &str) {
    assert_eq!(want.owner, got.source_owner, "{what}: owner");
    assert_eq!(want.local_id, got.source_local_id, "{what}: local id");
    same(want.original, got.original_damage, "{what}: original");
    same(want.amount, got.amount, "{what}: amount");
    assert_eq!(want.kind, got.damage_type, "{what}: type");
    if let Some(source) = want.source {
        assert_eq!(source, got.source_object, "{what}: source");
    }
}

// ── The delivery ───────────────────────────────────────────────────────────────

/// What the installed delivery saw, in the order the door raised it, and whether it
/// adjusts the batch between the two raises the way `llAdjustDamage` does
/// (`PhloxEngine.cs` 1932).
struct Tapped {
    halve: bool,
    seen: Mutex<Vec<DamageEntry>>,
    landed: Mutex<Vec<DamageEntry>>,
    kills: Mutex<Vec<u32>>,
}

impl Tapped {
    fn new(halve: bool) -> Tapped {
        Tapped {
            halve,
            seen: Mutex::new(Vec::new()),
            landed: Mutex::new(Vec::new()),
            kills: Mutex::new(Vec::new()),
        }
    }

    fn seen(&self) -> Vec<DamageEntry> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn landed(&self) -> Vec<DamageEntry> {
        self.landed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn kills(&self) -> Vec<u32> {
        self.kills.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl DamageListener for Tapped {
    fn avatar_damage(&self, _agent: Uuid, batch: &DamageBatch) -> DamagePosted {
        *self.seen.lock().unwrap_or_else(|e| e.into_inner()) = batch.snapshot();
        if self.halve {
            for index in 0..batch.len() {
                if let Some(entry) = batch.get(index) {
                    batch.adjust(index, entry.amount * 0.5);
                }
            }
        }
        // Nothing posted, so the door waits for nothing.
        DamagePosted::none()
    }

    fn avatar_damage_applied(&self, _agent: Uuid, batch: &DamageBatch) {
        *self.landed.lock().unwrap_or_else(|e| e.into_inner()) = batch.snapshot();
    }

    fn avatar_kill(&self, killer_local_id: u32, _agent: Uuid) {
        self.kills
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(killer_local_id);
    }
}

// ── One case ───────────────────────────────────────────────────────────────────

/// Builds the presence a case records, raises the batch through the door with the
/// case's own guards and announce flag, compares everything the recording holds for
/// it, and answers the presence, so a tick section can carry on from it.
fn door_case(
    items: &[Item],
    section: &str,
    name: &str,
    frametime: f32,
    halve: bool,
) -> AvatarHealth {
    let lines = case(items, section, name);
    let tapped = Tapped::new(halve);
    let mut health = AvatarHealth::new(frametime);
    if field(lines, "invulnerable ") == Some("false") {
        health.set_invulnerable(false);
    }
    let batch = DamageBatch::new(
        entries(field(lines, "entry ").unwrap_or("empty"))
            .into_iter()
            .map(|entry| owned(&entry))
            .collect(),
    );
    let outcome = apply_damage(
        &mut health,
        Door {
            agent: AGENT,
            viewer_god: field(lines, "god ") == Some("true"),
            listener: Some(&tapped),
            may_wait: true,
        },
        &batch,
        field(lines, "announce ") == Some("true"),
    );
    compare(name, lines, &health, &tapped, outcome.as_ref());
    health
}

/// Compares one case's recorded state with what the replay left behind: the health,
/// where `lastHealthSent` landed, the sends, the kills and the two raises.
fn compare(
    name: &str,
    lines: &[String],
    health: &AvatarHealth,
    tapped: &Tapped,
    outcome: Option<&DamageOutcome>,
) {
    same(
        number(field(lines, "health ").expect("a health")),
        health.health(),
        &format!("{name}: health"),
    );
    same(
        number(field(lines, "last-health-sent ").expect("a lastHealthSent")),
        health.last_health_sent(),
        &format!("{name}: lastHealthSent"),
    );

    let sent: Vec<f32> = fields(lines, "sent ")
        .iter()
        .map(|text| number(text))
        .collect();
    let kills: Vec<u32> = fields(lines, "kill ")
        .iter()
        .map(|one| {
            one.split_whitespace()
                .next()
                .expect("a killer id")
                .parse()
                .expect("a killer id")
        })
        .collect();
    match outcome {
        None => {
            assert!(
                sent.is_empty(),
                "{name}: the pin sent nothing, Ferroan sent {sent:?}"
            );
            assert!(
                kills.is_empty(),
                "{name}: the pin killed nothing, the recording says {kills:?}"
            );
        }
        Some(outcome) => {
            assert_eq!(
                sent.len(),
                usize::from(outcome.send.is_some()),
                "{name}: the number of sends"
            );
            if let (Some(want), Some(got)) = (sent.first().copied(), outcome.send) {
                same(want, got, &format!("{name}: SendHealth"));
            }
            assert_eq!(
                kills.len(),
                usize::from(outcome.kill.is_some()),
                "{name}: the number of kills"
            );
            assert_eq!(
                outcome.kill,
                kills.first().copied(),
                "{name}: TriggerAvatarKill's killer"
            );
        }
    }
    assert_eq!(
        kills,
        tapped.kills(),
        "{name}: the kills the delivery heard"
    );

    let want_seen: Vec<Entry> = field(lines, "raise on_damage ")
        .map(entries)
        .unwrap_or_default();
    let want_landed: Vec<Entry> = field(lines, "raise final_damage ")
        .map(entries)
        .unwrap_or_default();
    let got_seen = tapped.seen();
    let got_landed = tapped.landed();
    assert_eq!(
        want_seen.len(),
        got_seen.len(),
        "{name}: the entries on_damage was handed"
    );
    assert_eq!(
        want_landed.len(),
        got_landed.len(),
        "{name}: the entries final_damage was handed"
    );
    for (want, got) in want_seen.iter().zip(&got_seen) {
        same_entry(want, got, &format!("{name}: on_damage"));
    }
    for (want, got) in want_landed.iter().zip(&got_landed) {
        same_entry(want, got, &format!("{name}: final_damage"));
    }
}

// ── The tests ──────────────────────────────────────────────────────────────────

#[test]
fn the_fresh_presence_and_the_frame_time_match_the_recording() {
    let items = recording();
    let frametime = number(key(&items, "frametime ").expect("a frame time"));
    // The harness never reads `[Startup] FrameTime`, so the pin ran at the Scene
    // constructor's 0.0908 while Ferroan's frame runs at the shipped 0.0909
    // (`crates/ferroan-scene/src/frame.rs`, `FRAME_TIME`, which the frame's own
    // tests pin). The replay is at the recorded value, so the per-frame heal
    // arithmetic is compared like for like; the two constants are a documented
    // divergence, not a difference this test can settle.
    same(0.0908, frametime, "the harness's frame time");
    // `RegionSettings.cs` 148-152 defaults it false, and the scene starts false
    // until the region installs the stored row.
    assert_eq!(
        key(&items, "allow-damage ").expect("the region flag"),
        "false"
    );

    let fresh = case(&items, "defaults", "fresh");
    let health = AvatarHealth::new(frametime);
    same(
        number(field(fresh, "health ").expect("health")),
        health.health(),
        "fresh health",
    );
    assert_eq!(field(fresh, "invulnerable ").expect("Invulnerable"), "true");
    assert!(health.invulnerable());
    same(
        number(field(fresh, "heal-rate ").expect("HealRate")),
        health.heal_rate(),
        "fresh HealRate",
    );
    same(
        number(field(fresh, "heal-rate-per-frame ").expect("m_healRatePerFrame")),
        health.heal_rate_per_frame(),
        "fresh m_healRatePerFrame",
    );
    same(
        number(field(fresh, "last-health-sent ").expect("lastHealthSent")),
        health.last_health_sent(),
        "fresh lastHealthSent",
    );
}

#[test]
fn the_heal_rate_clamps_match_the_recording() {
    let items = recording();
    let frametime = number(key(&items, "frametime ").expect("a frame time"));
    let mut checked = 0;
    for item in &items {
        let Item::Key(line) = item else {
            continue;
        };
        let Some(rest) = line.strip_prefix("rate ") else {
            continue;
        };
        let (input, rest) = rest.split_once(" -> ").expect("a recorded rate");
        let (output, per_frame) = rest
            .split_once(" per-frame ")
            .expect("a recorded per-frame value");
        let mut health = AvatarHealth::new(frametime);
        health.set_heal_rate(number(input), Some(frametime));
        same(
            number(output),
            health.heal_rate(),
            &format!("HealRate {input}"),
        );
        same(
            number(per_frame),
            health.heal_rate_per_frame(),
            &format!("m_healRatePerFrame {input}"),
        );
        checked += 1;
    }
    // Eight: 150, 100, 0.5, 1, 0, -0, -5 and NaN. The `-0` is the one that tells
    // the pin's `<= 0` test from `clamp`, which would leave it signed.
    assert_eq!(checked, 8, "the recording's rate lines");
}

#[test]
fn the_heal_tick_matches_the_recording() {
    let items = recording();
    let frametime = number(key(&items, "frametime ").expect("a frame time"));
    let mut ticks = 0;
    for section in ["tick-clamp", "tick-delta"] {
        // The damage that precedes the ticks, then the rate the section runs at.
        let mut health = door_case(
            &items,
            section,
            &format!("{section}-damage"),
            frametime,
            false,
        );
        let rate = number(
            field(case(&items, section, &format!("{section}-0")), "heal-rate ")
                .expect("a heal rate"),
        );
        health.set_heal_rate(rate, Some(frametime));
        let mut index = 0;
        while has_case(&items, section, &format!("{section}-{index}")) {
            let lines = case(&items, section, &format!("{section}-{index}"));
            let sent = health.heal_tick();
            same(
                number(field(lines, "health ").expect("health")),
                health.health(),
                &format!("{section}-{index}: health"),
            );
            same(
                number(field(lines, "last-health-sent ").expect("lastHealthSent")),
                health.last_health_sent(),
                &format!("{section}-{index}: lastHealthSent"),
            );
            let recorded: Vec<f32> = fields(lines, "sent ")
                .iter()
                .map(|text| number(text))
                .collect();
            assert_eq!(
                recorded.len(),
                usize::from(sent.is_some()),
                "{section}-{index}: the number of sends"
            );
            if let (Some(want), Some(got)) = (recorded.first().copied(), sent) {
                same(want, got, &format!("{section}-{index}: SendHealth"));
            }
            index += 1;
            ticks += 1;
        }
        assert!(index > 0, "{section} recorded no ticks");
    }
    // Three clamping ticks and fifty under the delta rule. The second section's
    // sends land every twenty-third tick, which is where the 1.0 rule shows.
    assert_eq!(ticks, 53, "the recorded ticks");
}

#[test]
fn the_collision_batch_matches_the_recording() {
    let items = recording();
    let frametime = number(key(&items, "frametime ").expect("a frame time"));
    let mut checked = 0;
    for (name, lines) in cases_in(&items, "collision") {
        let tapped = Tapped::new(false);
        let mut health = AvatarHealth::new(frametime);
        if field(lines, "invulnerable ") == Some("false") {
            health.set_invulnerable(false);
        }
        let god = field(lines, "god ") == Some("true");
        let contacts: Vec<Contact> = fields(lines, "contact ")
            .iter()
            .map(|one| {
                let found: Vec<&str> = one.split_whitespace().collect();
                assert_eq!(found.len(), 2, "the contact {one:?}");
                Contact {
                    local_id: found[0].parse().expect("a local id"),
                    relative_speed: number(found[1]),
                }
            })
            .collect();
        // `part <localId> damage <F> volume-detect <bool> owner <uuid> root <rootId>`,
        // one line per part the case records; a linkset case carries both of its
        // parts, each with the group's root. The part's UUID is the recording's
        // `-`, so the replay supplies one.
        let parts: Vec<ContactPart> = fields(lines, "part ")
            .iter()
            .map(|one| {
                let found: Vec<&str> = one.split_whitespace().collect();
                assert_eq!(found.len(), 9, "the part {one:?}");
                ContactPart {
                    uuid: SOURCE,
                    owner: Uuid::parse_str(found[6]).expect("an owner"),
                    local_id: found[0].parse().expect("a local id"),
                    damage: number(found[2]),
                    volume_detect: found[4] == "true",
                    root_local_id: found[8].parse().expect("a root local id"),
                }
            })
            .collect();
        let built = collision_damage(&health, god, &contacts, |local_id| {
            parts.iter().find(|info| info.local_id == local_id).copied()
        });

        // The batch the pin handed its door is the batch this built, and the
        // deletions are the ones the recording read back off the scene.
        let want: Vec<Entry> = field(lines, "raise on_damage ")
            .map(entries)
            .unwrap_or_default();
        match &built {
            None => assert!(want.is_empty(), "{name}: the pin built no batch"),
            Some(built) => {
                assert_eq!(built.entries.len(), want.len(), "{name}: the entry count");
                for (recorded, got) in want.iter().zip(&built.entries) {
                    same_entry(recorded, got, name);
                }
                let deleted: Vec<u32> = fields(lines, "deleted ")
                    .iter()
                    .map(|text| text.parse().expect("a deleted local id"))
                    .collect();
                // The recording reads the scene back: a `deleted` line is every
                // contacted local id the scene held before the call and does not
                // hold after, so a part of a group an earlier contact in the same
                // call deleted is a deletion even though that contact itself
                // added nothing. The port lists the roots of the groups it
                // deleted; expand each to the contacted ids whose part belongs to
                // it, in contact order, and the two lists must be the same.
                let root_of = |local_id: u32| {
                    parts
                        .iter()
                        .find(|info| info.local_id == local_id)
                        .map(|info| info.root_local_id)
                };
                let gone: Vec<u32> = contacts
                    .iter()
                    .map(|contact| contact.local_id)
                    .filter(|local_id| {
                        *local_id != 0
                            && root_of(*local_id).is_some_and(|root| built.deleted.contains(&root))
                    })
                    .collect();
                assert_eq!(deleted, gone, "{name}: the roots deleted on contact");
            }
        }

        // 5794-5795: the collision path applies its batch with `announce` false.
        let outcome = built.as_ref().and_then(|built| {
            apply_damage(
                &mut health,
                Door {
                    agent: AGENT,
                    viewer_god: god,
                    listener: Some(&tapped),
                    may_wait: true,
                },
                &DamageBatch::new(built.entries.clone()),
                false,
            )
        });
        compare(name, lines, &health, &tapped, outcome.as_ref());
        checked += 1;
    }
    assert_eq!(checked, 12, "the recorded collision cases");
}

#[test]
fn the_door_matches_the_recording() {
    let items = recording();
    let frametime = number(key(&items, "frametime ").expect("a frame time"));
    let mut checked = 0;
    for (name, lines) in cases_in(&items, "door") {
        assert!(
            field(lines, "entry ").is_some(),
            "the door case {name} records no input batch"
        );
        // `adjust` is the case whose delivery rewrites the amount between the two
        // raises: `on_damage` is recorded as 20 and `final_damage` as 10, and the
        // health is 90. An implementation that landed the unadjusted amount, or that
        // raised the events the other way round, cannot match it.
        door_case(&items, "door", name, frametime, name == "adjust");
        checked += 1;
    }
    assert_eq!(checked, 14, "the recorded door cases");
}

#[test]
fn set_health_with_update_matches_the_recording() {
    let items = recording();
    let frametime = number(key(&items, "frametime ").expect("a frame time"));
    let mut checked = 0;
    for (name, lines) in cases_in(&items, "set-health-with-update") {
        let mut health = AvatarHealth::new(frametime);
        let asked = number(field(lines, "sent ").expect("a send"));
        let sent = set_health_with_update(&mut health, asked);
        same(
            number(field(lines, "health ").expect("health")),
            health.health(),
            name,
        );
        same(sent, asked, name);
        checked += 1;
    }
    assert_eq!(checked, 2, "the recorded setHealthWithUpdate cases");
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// damage.txt: P5.82's avatar health and damage (Q572), recorded from the pinned
// ScenePresence and not from a Ferroan round trip. One run on the pin's own
// harness: a real Scene, a real ScenePresence for a recording client, and the
// real Phlox engine subscribed to the three damage triggers before this set is
// (PhloxEngine.cs 456-457, at AddRegion), so the raises below are the ones the
// pin raises in production with nothing attached to walk.
//
// The pin's heal tick is private and driven only by EventManager.OnRegionHeartbeatEnd
// (ScenePresence.cs 1316-1358, EventManager.cs 1036), and the harness never raises
// one and stops the master thread (SchedulerHarness.cs 144), so every tick below
// is raised by hand through the public TriggerRegionHeartbeatEnd (EventManager.cs
// 3405) — which invokes it for every presence in the scene, so the two tick
// sections run before any other presence exists and the first leaves its subject
// at exactly 100, where the tick's own condition (1344) stops it. The pin's
// collision block is reached the way DamageDoorTests.cs 40-44 reaches it:
// PhysicsCollisionUpdate with an injected CollisionEventUpdate, no physics actor.
//
// What the recording holds, in order: the scene's own FrameTime and the stored
// AllowDamage default; a fresh presence's Health, Invulnerable, HealRate and the
// two private fields behind them (m_healRatePerFrame 393, lastHealthSent 1316);
// the HealRate setter's clamps at eight rates, each read back with the per-frame
// value it produced; the heal tick at two rates, one of which clamps at 100 and
// one of which stays under the pin's 1.0 delta rule for most ticks; the collision
// damage batch driven through PhysicsCollisionUpdate, one case per branch of
// ScenePresence.cs 5747-5795 (ground, damaged prim, a damage linkset struck at
// two parts in one frame, ordinary prim, volume detect, missing part, the
// Invulnerable guard and the god guard) with the batch both raises saw and the
// prims the pin deleted; and the door itself through ApplyDamage, with the
// announce rule, both clamps, the killer walk, the
// empty-batch, Invulnerable and god guards, an on_damage handler that adjusts the
// amount between the two raises, and setHealthWithUpdate.
//
// A prim-sourced entry's source UUID is written `-`. The helper that builds a
// collision prim (`SceneHelpers.AddSceneObject(scene, name, ownerId)`, the one the
// pin's own damage test uses) gives the part a random UUID, which a recording
// cannot hold; the ground's entry carries `UUID.Zero` and is written as itself.
// The door passes the source through untouched and Ferroan takes it from the
// caller, so there is no number to compare there. The local id, the owner, the
// amounts, the types, the sends, the kills and the deletes are recorded, and all
// of them are deterministic.
//
// Every float is written with "R" (Program.cs 247). The ground case at -10 m/s is
// the one that matters most: `0.01f * -10f * -10f` is 0.99999994 and not 1, the
// health it leaves is 99 and not 99.00000006 because the subtraction rounds at
// that magnitude, and the change the announce rule measures is therefore exactly
// 1.0, which its `> 1.0` refuses. A recording written in round numbers cannot
// tell that from an implementation that rounded the product or compared with >=.
// A `sent` line is one ControllingClient.SendHealth call in order, and its absence
// is the pin's silence. `raise` lines are the batches the two triggers were handed, and
// both triggers get the same List instance (5828 and 5844), so the adjust case's
// two lines differ only if the handler changed the amount between them.
//
// What this recording does NOT hold: the 500 ms bounded wait and the
// script-thread skip (PhloxEngine.cs 1857, 1877 and 1888). The engine's own
// handler runs here and posts nothing, because the presence has no attachments,
// and Ferroan has none either (P2.13a-g), so neither side can observe the wait
// from a recording. It is proved on the Ferroan side by a delivery that is a
// handler thread; docs/found/Q572.md records the gap.
//
// The Rust replay is crates/ferroan-scene/tests/health_oracle.rs, which reads this
// file through include_str! and compares every line the set writes.

using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class DamageSet : RecordingSet
    {
        /// The recording client. `TestClient.SendHealth` (TestClient.cs 1151) is
        /// not virtual, so `override` is impossible and `new` hiding is invisible
        /// at the interface-typed call sites (ScenePresence.cs 1351, 1356, 5802,
        /// 5848 and 5854 all go through `ControllingClient`, typed `IClientAPI`).
        /// An explicit re-implementation of `IClientAPI` on the subclass is the one
        /// form that intercepts it, and staying a `TestClient` keeps `IClientCore`
        /// (772-775) working, which a proxy implementing only `IClientAPI` would
        /// not.
        private sealed class HealthClient : TestClient, IClientAPI
        {
            public readonly List<float> Sent = new();

            public HealthClient(AgentCircuitData agentData, Scene scene)
                : base(agentData, scene) { }

            void IClientAPI.SendHealth(float health) => Sent.Add(health);
        }

        /// Ids this set names, chosen so no other set uses them.
        private static readonly UUID Subject = new("00000000-0000-0000-0000-000000005733");
        private static readonly UUID Slow = new("00000000-0000-0000-0000-000000005734");
        private static readonly UUID Healed = new("00000000-0000-0000-0000-000000005735");
        private static readonly UUID Owner = new("00000000-0000-0000-0000-000000005732");
        private static readonly UUID Source = new("00000000-0000-0000-0000-000000005731");

        public override string Name => "damage";

        /// The `llAdjustDamage` shape's arming flag, a field rather than a local
        /// so the handler that reads it and the case that arms it are one state.
        private bool adjust;

        public override string Record(string revision, bool yengine)
        {
            var sb = new StringBuilder();
            Line(sb, "pin " + revision);
            Line(sb, "engine InWorldz.Phlox");

            using var h = new SchedulerHarness(withYEngine: yengine);
            RequireEngines(h, yengine);

            // The pin seeds its local-id allocator from `Random.Shared`
            // (`Scene.cs` 870, over the field's declared 720000 at `SceneBase.cs`
            // 104), so an allocated local id is different in every run and a
            // recording cannot hold one. The counter is pinned to the value the
            // field declares before anything below is created, and every id in the
            // recording is then the pin's own allocation from that base.
            typeof(SceneBase)
                .GetField("m_lastAllocatedLocalId", BindingFlags.NonPublic | BindingFlags.Instance)!
                .SetValue(h.Scene, 720000);

            // The recorder subscribes first, so its `on_damage` line is the batch
            // as the trigger was handed it and the adjuster below runs after it.
            var raises = new List<string>();
            var kills = new List<uint>();
            var killed = new List<UUID>();
            h.Scene.EventManager.OnAvatarDamage += (_, batch) =>
                raises.Add("on_damage " + Batch(batch));
            h.Scene.EventManager.OnAvatarDamageApplied += (_, batch) =>
                raises.Add("final_damage " + Batch(batch));
            h.Scene.EventManager.OnAvatarKilled += (killer, who) =>
            {
                kills.Add(killer);
                killed.Add(who.UUID);
            };
            // The `llAdjustDamage` shape (PhloxEngine.cs 1932): a handler that
            // rewrites `Amount` and leaves `OriginalDamage` alone, armed for one
            // case.
            h.Scene.EventManager.OnAvatarDamage += (_, batch) =>
            {
                if (!adjust) return;
                foreach (DamageEntry entry in batch) entry.Amount *= 0.5f;
            };

            Line(sb, "section scene");
            Line(sb, "frametime " + F(h.Scene.FrameTime));
            Line(sb, "allow-damage " + Lower(h.Scene.RegionInfo.RegionSettings.AllowDamage));

            var (sp, client) = Presence(h, Subject);

            Line(sb, "section defaults");
            Line(sb, "case fresh");
            Line(sb, "health " + F(sp.Health));
            Line(sb, "invulnerable " + Lower(sp.Invulnerable));
            Line(sb, "heal-rate " + F(sp.HealRate));
            Line(sb, "heal-rate-per-frame " + F(PerFrame(sp)));
            Line(sb, "last-health-sent " + F(LastSent(sp)));

            Line(sb, "section heal-rate");
            foreach (float rate in new[] { 150f, 100f, 0.5f, 1f, 0f, -0f, -5f, float.NaN })
            {
                sp.HealRate = rate;
                Line(sb, "rate " + F(rate) + " -> " + F(sp.HealRate) + " per-frame " + F(PerFrame(sp)));
            }

            Line(sb, "section tick-clamp");
            // A rate of 100 makes the per-frame value 100 * FrameTime, so two ticks
            // from 90 reach the clamp at 100 and the delta send on the way. The
            // subject is left at exactly 100, where the tick's own condition stops
            // it, so the section below cannot be healed by this one's trigger.
            sp.Invulnerable = false;
            sp.HealRate = 100f;
            DoorCase(sb, sp, client, raises, kills, killed, "tick-clamp-damage",
                Entry(Source, Owner, 77, 10f, 0), true);
            Ticks(sb, h, sp, client, "tick-clamp", 3);

            Line(sb, "section tick-delta");
            // A rate of 0.5 leaves the per-frame value far under the pin's 1.0 delta
            // rule, so most ticks send nothing, and the ticks that do are where
            // `lastHealthSent` moved to.
            var (slow, slowClient) = Presence(h, Slow);
            slow.Invulnerable = false;
            slow.HealRate = 0.5f;
            DoorCase(sb, slow, slowClient, raises, kills, killed, "tick-delta-damage",
                Entry(Source, Owner, 77, 10f, 0), true);
            Ticks(sb, h, slow, slowClient, "tick-delta", 50);

            Line(sb, "section collision");
            Collision(sb, h, raises, kills, killed);

            Line(sb, "section door");
            Doors(sb, h, raises, kills, killed);

            Line(sb, "section set-health-with-update");
            var (healed, healedClient) = Presence(h, Healed);
            healed.setHealthWithUpdate(42f);
            Case(sb, "set-health-with-update");
            Line(sb, "health " + F(healed.Health));
            foreach (float sent in healedClient.Sent) Line(sb, "sent " + F(sent));
            // 5799-5803 has no Invulnerable, IsViewerUIGod or AllowDamage gate and
            // no clamp of its own: its callers clamp first where they mean to.
            healedClient.Sent.Clear();
            healed.setHealthWithUpdate(150f);
            Case(sb, "set-health-with-update-past-100");
            Line(sb, "health " + F(healed.Health));
            foreach (float sent in healedClient.Sent) Line(sb, "sent " + F(sent));

            return sb.ToString();
        }

        // ── Presence, client and the pin's private fields ──────────────────────

        /// A presence for a recording client, the way `SchedulerHarness.AddClient`
        /// (SchedulerHarness.cs 359-363) makes one but with the client this set
        /// needs. `SceneHelpers.AddScenePresence(scene, client, agentData)`
        /// (SceneHelpers.cs 543-560) runs the same four stages.
        private static (ScenePresence Sp, HealthClient Client) Presence(SchedulerHarness h, UUID id)
        {
            var agentData = SceneHelpers.GenerateAgentData(id);
            var client = new HealthClient(agentData, h.Scene);
            return (SceneHelpers.AddScenePresence(h.Scene, client, agentData), client);
        }

        /// A vulnerable presence: `Invulnerable` defaults true (ScenePresence.cs
        /// 598) and its setter heals to 100 when set true (601-606), so only the
        /// false direction is used here.
        private static (ScenePresence Sp, HealthClient Client) Vulnerable(SchedulerHarness h, UUID id)
        {
            var (sp, client) = Presence(h, id);
            sp.Invulnerable = false;
            return (sp, client);
        }

        private static float PerFrame(ScenePresence sp)
            => (float)typeof(ScenePresence)
                .GetField("m_healRatePerFrame", BindingFlags.NonPublic | BindingFlags.Instance)!
                .GetValue(sp)!;

        private static float LastSent(ScenePresence sp)
            => (float)typeof(ScenePresence)
                .GetField("lastHealthSent", BindingFlags.NonPublic | BindingFlags.Instance)!
                .GetValue(sp)!;

        private static string Lower(bool value) => value ? "true" : "false";

        private static void Case(StringBuilder sb, string name) => Line(sb, "case " + name);

        // ── Batch text ─────────────────────────────────────────────────────────

        /// One entry per `;`, in the list's own order: source, owner, local id,
        /// `OriginalDamage`, then `Amount`. The two are recorded apart because
        /// `OriginalDamage` never changes and `Amount` is what a handler rewrites
        /// (DamageEntry.cs 22-53). Both triggers are handed the same instance, so
        /// the text is built inside each handler.
        private static string Batch(List<DamageEntry> batch)
        {
            var sb = new StringBuilder();
            foreach (DamageEntry entry in batch)
            {
                if (sb.Length > 0) sb.Append(';');
                // The ground's entry carries `UUID.Zero`; a prim's carries the
                // part's UUID, which the helper randomises (see `Prim`), so a
                // recording cannot hold it and writes a dash.
                sb.Append(entry.SourceObject == UUID.Zero ? entry.SourceObject.ToString() : "-").Append(' ')
                    .Append(entry.SourceOwner).Append(' ')
                    .Append(entry.SourceLocalId).Append(' ')
                    .Append(F(entry.OriginalDamage)).Append(' ')
                    .Append(F(entry.Amount)).Append(' ')
                    .Append(entry.DamageType);
            }
            return sb.Length == 0 ? "empty" : sb.ToString();
        }

        private static DamageEntry Entry(UUID source, UUID owner, uint localId, float amount, int type)
            => new(source, owner, localId, amount, type);

        // ── The heal tick ──────────────────────────────────────────────────────

        /// Raises `count` heartbeats and writes, for each, the health, where
        /// `lastHealthSent` landed and the sends the tick produced. A tick that
        /// sends nothing writes no `sent` line.
        private static void Ticks(
            StringBuilder sb, SchedulerHarness h, ScenePresence sp, HealthClient client,
            string name, int count)
        {
            for (int i = 0; i < count; i++)
            {
                client.Sent.Clear();
                h.Scene.EventManager.TriggerRegionHeartbeatEnd(h.Scene);
                Case(sb, name + "-" + i);
                Line(sb, "heal-rate " + F(sp.HealRate));
                Line(sb, "health " + F(sp.Health));
                Line(sb, "last-health-sent " + F(LastSent(sp)));
                foreach (float sent in client.Sent) Line(sb, "sent " + F(sent));
            }
        }

        // ── One door call ──────────────────────────────────────────────────────

        /// Writes what one door call left behind: the health, where
        /// `lastHealthSent` is, the sends, the kills and the two raises in the
        /// order the pin raised them.
        private static void WriteTail(
            StringBuilder sb, ScenePresence sp, HealthClient client, List<string> raises,
            List<uint> kills, List<UUID> killed)
        {
            // The two guards the door and the collision block both test, read back
            // off the presence so a case cannot be misread as "the batch was empty"
            // when the guard took it (5748 and 5822).
            Line(sb, "invulnerable " + Lower(sp.Invulnerable));
            Line(sb, "god " + Lower(sp.IsViewerUIGod));
            Line(sb, "health " + F(sp.Health));
            Line(sb, "last-health-sent " + F(LastSent(sp)));
            foreach (float sent in client.Sent) Line(sb, "sent " + F(sent));
            Line(sb, "kills " + kills.Count);
            for (int i = 0; i < kills.Count; i++) Line(sb, "kill " + kills[i] + " " + killed[i]);
            foreach (string raise in raises) Line(sb, "raise " + raise);
        }

        private static void Clear(
            HealthClient client, List<string> raises, List<uint> kills, List<UUID> killed)
        {
            client.Sent.Clear();
            raises.Clear();
            kills.Clear();
            killed.Clear();
        }

        private static void DoorCase(
            StringBuilder sb, ScenePresence sp, HealthClient client,
            List<string> raises, List<uint> kills, List<UUID> killed, string name,
            DamageEntry entry, bool announce)
        {
            Clear(client, raises, kills, killed);
            Case(sb, name);
            Line(sb, "announce " + Lower(announce));
            Line(sb, "entry " + Batch(new List<DamageEntry> { entry }));
            sp.ApplyDamage(new List<DamageEntry> { entry }, announce);
            WriteTail(sb, sp, client, raises, kills, killed);
        }

        // ── The collision batch ────────────────────────────────────────────────

        private static CollisionEventUpdate Contacts(
            params (uint LocalId, float RelativeSpeed)[] contacts)
        {
            var map = new Dictionary<uint, ContactPoint>();
            foreach ((uint localId, float speed) in contacts)
                map[localId] = new ContactPoint(Vector3.Zero, Vector3.UnitZ, 0f) { RelativeSpeed = speed };
            return new CollisionEventUpdate(map);
        }

        /// A prim for a collision case, built the way the pin's own damage test
        /// builds one (`DamageDoorTests.cs` 51-53): `SceneHelpers.AddSceneObject`
        /// with a name and an owner. The pinned-tail overload
        /// (`CreateSceneObject` + `AddNewSceneObject`) is refused by the scene
        /// graph for these UUIDs, which the helper's random UUID is not, so the
        /// recording cannot hold the part's UUID and writes `-` for it (see the
        /// header). The local id the scene allocates is recorded, not assumed.
        private static SceneObjectPart Prim(SchedulerHarness h, string name, float damage, bool volumeDetect)
        {
            var group = SceneHelpers.AddSceneObject(h.Scene, name, Owner);
            Require(
                group.RootPart.LocalId != 0,
                "the collision prim '" + name + "' was added without a local id");
            group.Damage = damage;
            if (volumeDetect) group.RootPart.VolumeDetectActive = true;
            return group.RootPart;
        }

        /// One collision case: the parts and the contacts as the run handed them,
        /// then what `PhysicsCollisionUpdate` left behind. Each part carries the
        /// local id of its group's root — the identity the pin's deletion targets,
        /// since 5780 deletes `part.ParentGroup` and every part of one group
        /// shares it. A part is recorded as deleted only when the scene held it
        /// before the call and not after, so a contact whose part was never there
        /// (5773's skip) is not a deletion, and a part of a group an earlier
        /// contact in the same call deleted is a deletion even though that contact
        /// itself added nothing (SceneGraph.cs 590-595 removes every part of the
        /// group and 1279-1280 refuses a deleted group).
        private static void Collide(
            StringBuilder sb, SchedulerHarness h, ScenePresence sp, HealthClient client,
            List<string> raises, List<uint> kills, List<UUID> killed, string name,
            CollisionEventUpdate contacts, SceneObjectPart[]? parts)
        {
            Clear(client, raises, kills, killed);
            Case(sb, name);
            if (parts is not null)
                foreach (SceneObjectPart part in parts)
                    Line(sb, "part " + part.LocalId + " damage " + F(part.ParentGroup.Damage)
                        + " volume-detect " + Lower(part.ParentGroup.IsVolumeDetect)
                        + " owner " + part.OwnerID
                        + " root " + part.ParentGroup.RootPart.LocalId);
            var present = new List<uint>();
            foreach (uint localId in contacts.m_objCollisionList.Keys)
            {
                Line(sb, "contact " + localId + " " + F(contacts.m_objCollisionList[localId].RelativeSpeed));
                if (localId != 0 && h.Scene.GetSceneObjectPart(localId) != null) present.Add(localId);
            }
            sp.PhysicsCollisionUpdate(contacts);
            WriteTail(sb, sp, client, raises, kills, killed);
            foreach (uint localId in present)
                if (h.Scene.GetSceneObjectPart(localId) == null)
                    Line(sb, "deleted " + localId);
        }

        private static void Collision(
            StringBuilder sb, SchedulerHarness h, List<string> raises, List<uint> kills,
            List<UUID> killed)
        {
            // A ground fall at -10 m/s is `0.01f * -10f * -10f`, which is
            // 0.99999994 in f32 and not 1: the product lands exactly on
            // 1 - 2^-24. The health is then 99, because subtracting it from 100
            // rounds to 99 at that magnitude, so the change the announce rule
            // measures is exactly 1.0 and its `> 1.0` refuses it. That is why
            // DamageDoorTests.cs 71 asserts the health with a tolerance. At -20 m/s
            // the product is 4.0 and the rule sends.
            var (ground, groundClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005740"));
            Collide(sb, h, ground, groundClient, raises, kills, killed, "ground-10",
                Contacts((0, -10f)), null);
            ground.Health = 100f;
            Collide(sb, h, ground, groundClient, raises, kills, killed, "ground-20",
                Contacts((0, -20f)), null);
            ground.Health = 100f;
            Collide(sb, h, ground, groundClient, raises, kills, killed, "ground-slow",
                Contacts((0, -3f)), null);
            ground.Health = 100f;
            Collide(sb, h, ground, groundClient, raises, kills, killed, "ground-zero",
                Contacts((0, 0f)), null);
            ground.Health = 100f;

            // A prim whose group carries Damage deals that damage at any relative
            // speed and dies on the contact (5775-5780).
            var (damaged, damagedClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005741"));
            var hot = Prim(h, "spike", 25f, false);
            Collide(sb, h, damaged, damagedClient, raises, kills, killed, "prim-damage",
                Contacts((hot.LocalId, -1f)), new[] { hot });

            // Two parts of one damage linkset, both in one contact set, the
            // child first: the first contact deals the group damage and deletes
            // the group synchronously (5778-5780), which removes every part of
            // it from the scene's part table (SceneGraph.cs 590-595) and marks
            // it IsDeleted (SceneObjectGroup.cs 3017), so the second contact's
            // GetSceneObjectPart answers null (SceneGraph.cs 1279-1280) and
            // adds nothing. One entry, carrying the struck child's local id
            // (5778), one deleted group listed by its root rather than by the
            // struck part, and the health drops once — an implementation that
            // dealt the group damage per contact would deal it twice here, and
            // one that listed the struck part instead of the group's root would
            // not match the deleted lines.
            var (twoparts, twopartsClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005747"));
            var linkRootGroup = SceneHelpers.AddSceneObject(h.Scene, "linkroot", Owner);
            var linkChildGroup = SceneHelpers.AddSceneObject(h.Scene, "linkchild", Owner);
            var rootPart = linkRootGroup.RootPart;
            var childPart = linkChildGroup.RootPart;
            linkRootGroup.LinkToGroup(linkChildGroup);
            Require(
                childPart.ParentID == rootPart.LocalId
                    && childPart.ParentGroup.RootPart.LocalId == rootPart.LocalId,
                "the two prims did not link into one group");
            linkRootGroup.Damage = 25f;
            Collide(sb, h, twoparts, twopartsClient, raises, kills, killed, "two-parts-one-group",
                Contacts((childPart.LocalId, -1f), (rootPart.LocalId, -1f)),
                new[] { childPart, rootPart });

            // An ordinary prim at -10 m/s is `0.005f * 100`, 0.5: a real entry, and
            // under the announce rule, so the pin is silent.
            var (ordinary, ordinaryClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005742"));
            var plain = Prim(h, "plain", 0f, false);
            Collide(sb, h, ordinary, ordinaryClient, raises, kills, killed, "prim-speed",
                Contacts((plain.LocalId, -10f)), new[] { plain });
            ordinary.Health = 100f;
            Collide(sb, h, ordinary, ordinaryClient, raises, kills, killed, "prim-slow",
                Contacts((plain.LocalId, -3f)), new[] { plain });
            ordinary.Health = 100f;

            // A volume-detect part contributes nothing at any speed (5773),
            // and does not die either.
            var (detect, detectClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005743"));
            var ghost = Prim(h, "ghost", 30f, true);
            Collide(sb, h, detect, detectClient, raises, kills, killed, "volume-detect",
                Contacts((ghost.LocalId, -20f)), new[] { ghost });

            // A contact whose part is gone is skipped without an entry (5773), and
            // is not a deletion: the scene never held it.
            var (missing, missingClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005744"));
            Collide(sb, h, missing, missingClient, raises, kills, killed, "missing-part",
                Contacts((0x57ff, -20f)), null);

            // Both guards at 5748, before the batch is built: an invulnerable
            // presence and a god viewer take nothing.
            var (shielded, shieldedClient) = Presence(h, new UUID("00000000-0000-0000-0000-000000005745"));
            Collide(sb, h, shielded, shieldedClient, raises, kills, killed, "invulnerable",
                Contacts((0, -20f)), null);
            var (god, godClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005746"));
            god.IsViewerUIGod = true;
            Collide(sb, h, god, godClient, raises, kills, killed, "god-viewer",
                Contacts((0, -20f)), null);
        }

        // ── The door ───────────────────────────────────────────────────────────

        private void Doors(
            StringBuilder sb, SchedulerHarness h, List<string> raises, List<uint> kills,
            List<UUID> killed)
        {
            // The plain case: one entry, the amount lands, the announce rule sends.
            var (plain, plainClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005750"));
            DoorCase(sb, plain, plainClient, raises, kills, killed, "plain",
                Entry(Source, Owner, 77, 10f, 0), true);

            // 5838-5839: the upper clamp. The amounts subtract, so it takes a
            // negative one — a handler that adjusts an entry below zero, or an
            // `llAdjustDamage` answering a heal. Health 90 plus 20 is 110, which
            // clamps to 100 and the announce rule sends.
            plain.Health = 90f;
            DoorCase(sb, plain, plainClient, raises, kills, killed, "clamp-above-100",
                Entry(Source, Owner, 77, -20f, 0), true);

            // 5840-5851: health 0, the client told, `TriggerAvatarKill` once with
            // the killing entry's local id.
            var (dead, deadClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005751"));
            DoorCase(sb, dead, deadClient, raises, kills, killed, "death",
                Entry(Source, Owner, 77, 100f, 0), true);

            // The killer walk at 5831-5836 skips a ground entry, so a death whose
            // last entry is the ground's keeps the killer at 0.
            var (groundDeath, groundDeathClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005752"));
            DoorCase(sb, groundDeath, groundDeathClient, raises, kills, killed, "death-ground",
                Entry(UUID.Zero, UUID.Zero, 0, 100f, DamageEntry.TYPE_IMPACT), true);

            // Two entries, the first of which does not finish the presence and the
            // second of which does: the walk at 5831-5836 tests `Health <= 0` per
            // entry and skips a ground entry's local id, so the killer stays 0 even
            // though a prim hit the presence first.
            var (walked, walkedClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005753"));
            Clear(walkedClient, raises, kills, killed);
            Case(sb, "death-then-ground");
            Line(sb, "announce true");
            Line(sb, "entry " + Batch(new List<DamageEntry>
            {
                Entry(Source, Owner, 77, 60f, 0),
                Entry(UUID.Zero, UUID.Zero, 0, 60f, DamageEntry.TYPE_IMPACT),
            }));
            walked.ApplyDamage(new List<DamageEntry>
            {
                Entry(Source, Owner, 77, 60f, 0),
                Entry(UUID.Zero, UUID.Zero, 0, 60f, DamageEntry.TYPE_IMPACT),
            }, true);
            WriteTail(sb, walked, walkedClient, raises, kills, killed);

            // The complement of `death-then-ground`: here the prim does finish the
            // presence, so the walk at 5831-5836 has taken the killer before the
            // ground entry arrives, and the ground's local id of 0 cannot take it
            // away again. A walk that assigned the killer from every entry that
            // left health at or below zero would answer 0 here; `death-then-ground`
            // cannot tell that apart, because its prim never crosses zero.
            var (killer, killerClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005762"));
            Clear(killerClient, raises, kills, killed);
            Case(sb, "death-kill-then-ground");
            Line(sb, "announce true");
            Line(sb, "entry " + Batch(new List<DamageEntry>
            {
                Entry(Source, Owner, 77, 120f, 0),
                Entry(UUID.Zero, UUID.Zero, 0, 5f, DamageEntry.TYPE_IMPACT),
            }));
            killer.ApplyDamage(new List<DamageEntry>
            {
                Entry(Source, Owner, 77, 120f, 0),
                Entry(UUID.Zero, UUID.Zero, 0, 5f, DamageEntry.TYPE_IMPACT),
            }, true);
            WriteTail(sb, killer, killerClient, raises, kills, killed);

            // The same two amounts with a second prim instead of the ground: the
            // killer is the last entry whose local id is not 0 and that left health
            // at or below zero, so it is 78 and not 77.
            var (twice, twiceClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005760"));
            Clear(twiceClient, raises, kills, killed);
            Case(sb, "death-two-prims");
            Line(sb, "announce true");
            Line(sb, "entry " + Batch(new List<DamageEntry>
            {
                Entry(Source, Owner, 77, 60f, 0),
                Entry(Source, Owner, 78, 60f, 0),
            }));
            twice.ApplyDamage(new List<DamageEntry>
            {
                Entry(Source, Owner, 77, 60f, 0),
                Entry(Source, Owner, 78, 60f, 0),
            }, true);
            WriteTail(sb, twice, twiceClient, raises, kills, killed);

            // Two entries that each leave health at or below zero. The walk at
            // 5831-5836 keeps the last one whose local id is not 0, so the killer
            // is 78; an implementation that kept the first would answer 77, and
            // `death-two-prims` above cannot tell the two apart because only its
            // second entry crosses zero.
            var (over, overClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005761"));
            Clear(overClient, raises, kills, killed);
            Case(sb, "death-two-over");
            Line(sb, "announce true");
            Line(sb, "entry " + Batch(new List<DamageEntry>
            {
                Entry(Source, Owner, 77, 120f, 0),
                Entry(Source, Owner, 78, 10f, 0),
            }));
            over.ApplyDamage(new List<DamageEntry>
            {
                Entry(Source, Owner, 77, 120f, 0),
                Entry(Source, Owner, 78, 10f, 0),
            }, true);
            WriteTail(sb, over, overClient, raises, kills, killed);

            // 5853-5854: the collision path's rule against per-frame spam. A hit of
            // 0.5 with announce false sends nothing; 4.0 with announce false sends.
            var (quiet, quietClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005754"));
            DoorCase(sb, quiet, quietClient, raises, kills, killed, "announce-off-small",
                Entry(Source, Owner, 77, 0.5f, 0), false);
            quiet.Health = 100f;
            DoorCase(sb, quiet, quietClient, raises, kills, killed, "announce-off-large",
                Entry(Source, Owner, 77, 4f, 0), false);

            // 5820-5822: an empty batch raises nothing and sends nothing. (The
            // pin's null guard has no Rust counterpart: a batch is a reference.)
            var (empty, emptyClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005755"));
            Clear(emptyClient, raises, kills, killed);
            Case(sb, "empty-batch");
            Line(sb, "announce true");
            Line(sb, "entry empty");
            empty.ApplyDamage(new List<DamageEntry>(), true);
            WriteTail(sb, empty, emptyClient, raises, kills, killed);

            // The same two guards the collision path takes, at 5822.
            var (shielded, shieldedClient) = Presence(h, new UUID("00000000-0000-0000-0000-000000005756"));
            DoorCase(sb, shielded, shieldedClient, raises, kills, killed, "invulnerable",
                Entry(Source, Owner, 77, 10f, 0), true);
            var (god, godClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005757"));
            god.IsViewerUIGod = true;
            DoorCase(sb, god, godClient, raises, kills, killed, "god-viewer",
                Entry(Source, Owner, 77, 10f, 0), true);

            // The damage type rides through the entry untouched.
            var (typed, typedClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005758"));
            DoorCase(sb, typed, typedClient, raises, kills, killed, "type-fire",
                Entry(Source, Owner, 77, 20f, 5), true);

            // The adjust case: a handler that rewrites `Amount` between the two
            // raises. `on_damage` is recorded as 20, `final_damage` as 10, and the
            // health is 90 — so an implementation that landed the unadjusted amount
            // or raised the events in the other order cannot match this.
            var (adjusted, adjustedClient) = Vulnerable(h, new UUID("00000000-0000-0000-0000-000000005759"));
            adjust = true;
            DoorCase(sb, adjusted, adjustedClient, raises, kills, killed, "adjust",
                Entry(Source, Owner, 77, 20f, 0), true);
            adjust = false;
        }
    }
}
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// region-say-owner-say.txt: P4.F3.2's recording (Q365) — llRegionSay,
// llRegionSayTo and llOwnerSay. One Phlox engine, one scene, fourteen sections,
// and every one of them reads the pin's own path rather than a stub. The three
// calls do not share a route, and that is what this set is for:
//
//   llRegionSay  LSLSystemAPI.cs 1607-1618 at Pin10 7dbaf74dd6. Channel 0 is a
//                refusal: ScriptShoutError (269-272) → ShoutError (658-662) →
//                HostSimChat(CapChatBytes("Script error: " + text), Say,
//                DEBUG_CHANNEL), so the refusal IS a chat line, and the call
//                returns without a sleep of its own. Any other channel takes
//                CapCharacters (1585-1591) and HostSimChat speaks
//                ChatTypeEnum.Region through Scene.SimChat (670-683), which the
//                chat module answers for the viewers on channel 0 and
//                DEBUG_CHANNEL alone (ChatModule.cs 189-195 returns before the
//                delivery for any other channel; 212 rewrites object chat on
//                DEBUG_CHANNEL to type 6 in place; 289-291 keeps it to the
//                speaking part's owner) and the script engine's listen manager
//                answers for the scripts (PhloxEngine.cs 1042-1046 →
//                PhloxListenManager.DeliverChat 485-577, whose 506-507 give
//                Region the whole region's reach).
//   llRegionSayTo LSLSystemAPI.cs 1640-1676. Never reaches Scene.SimChat at
//                all, so no chat line and no chat-module viewer packet exists
//                for it. DEBUG_CHANNEL is a refusal; a key that does not parse
//                or is NULL_KEY returns with nothing; the text takes
//                CapChatBytes (1573-1582, UTF-8 bytes and not characters);
//                channel 0 to a presence that is not a child agent is a direct
//                SendChatMessage of ChatTypeEnum.Direct with the prim as both
//                the source and the owner id; and then — unconditionally, on
//                every call that got that far — ListenManager.DeliverChat of
//                type Direct addressed to the destination, which reaches a
//                listen whose prim is the destination or whose prim is the
//                destination avatar's attachment (DestIdMatches 589-596). The
//                WorldComm DeliverMessageTo half (1668-1674) is not ported to
//                Ferroan and is not recorded.
//   llOwnerSay   LSLSystemAPI.cs 1594-1605. Likewise never reaches
//                Scene.SimChat: one SendChatMessage of ChatTypeEnum.Owner to
//                the owner's presence, the prim as both the source and the
//                owner id, no text cut, no listen — and a presence test with no
//                IsChildAgent arm. SceneGraph.GetScenePresence (995-1019) reads
//                m_scenePresenceMap, which holds root and child presences alike,
//                so an owner seated as a child agent IS served. That is the
//                ownerpresent section's seat, and the contrast with
//                llRegionSayTo's 1653 `!sp.IsChildAgent` is the row's sharpest
//                pair.
//
// How the file reads, one keyword per line:
//
//   pin <sha>            the revision this run was recorded at.
//   engine <name>        the engine the scripts ran on.
//   caps per-script <n> per-region <n> rate <n>
//                        the listen caps the engine enforces, read back from
//                        it, as listens.txt and whisper-say-shout.txt do.
//   ranges whisper <n> say <n> shout <n>
//                        the three chat ranges the engine enforces, read back
//                        from its own fields, so the reach a section's listens
//                        show is a number this file carries and not a claim.
//   debug <n>            DEBUG_CHANNEL, the constant ChatModule.cs 44 carries.
//   seat <name> <uuid> at <x> <y> <z> child <true|false>
//                        a viewer presence seated for the whole run, in the
//                        order the sections reach them. <child> is the
//                        presence's own IsChildAgent flag read back after the
//                        seat is made, so the recording states the state the
//                        pin's two tests read rather than assuming it: a
//                        ScenePresence is constructed a child
//                        (ScenePresence.cs 1185) and the harness's arrival
//                        promotes it (CompleteMovement → MakeRootAgent,
//                        1435-1485), which is the promotion RegionIdentity.cs
//                        209-226 repeats for a seat that must read root. The
//                        child seat is seated the pin's own child way,
//                        SceneHelpers.AddChildScenePresence, which introduces
//                        the agent and stops before that promotion.
//   section <name>       one run below; the keywords that follow belong to it.
//   speaker <name> <uuid> at <x> <y> <z> owner <uuid>
//                        the prim this section rezzes and drives, and the
//                        OwnerID its group carries — the id llOwnerSay reads
//                        (1595), the owner the chat module keeps DEBUG_CHANNEL
//                        chat to (ChatModule.cs 250, 289-291) and the owner
//                        DestIdMatches' second arm compares for an attachment
//                        (PhloxListenManager.cs 594-595).
//   listener <name> <uuid> at <x> <y> <z> owner <uuid> worn <uuid|-> channel <n>
//                        a prim whose script holds one llListen, declared here in
//                        the section that first uses it and registered for the
//                        rest of the run, as whisper-say-shout.txt's are.
//                        <channel> is the channel its llListen holds, read off
//                        the registration the row's own section drove, so a
//                        section's heard rows and its silences can be told apart
//                        by channel rather than by name alone. <worn> is the
//                        group's AttachedAvatar when the prim is an attachment
//                        and "-" when it is not; an attachment's OwnerID is the
//                        avatar it is worn by, which is the id DestIdMatches'
//                        second arm compares (PhloxListenManager.cs 594-595).
//   line <kind> <channel> at <x> <y> <z> name <hex> from <uuid> owner <uuid>
//                        message <hex>
//                        one chat line as Scene.SimChat raised it, recorded by
//                        a hook subscribed before the chat module's, so <kind>
//                        is the type the script SPOKE (region, say) and not the
//                        DebugChannel the module rewrites object chat to in
//                        place (ChatModule.cs 212). llRegionSayTo and llOwnerSay
//                        raise no line at all: neither calls HostSimChat, so a
//                        section of either with no line row under it is the
//                        pin's evidence and not a gap.
//   viewer <seat> type <t> source <s> audible <a> from <uuid> owner <uuid> at
//                        <x> <y> <z> name <hex> message <hex>
//                        one SendChatMessage call the pin made to that seat,
//                        with the arguments as passed (LLClientView.cs
//                        1115-1148). Type 6 is the module's DEBUG_CHANNEL
//                        rewrite, 8 is llOwnerSay's and 9 is llRegionSayTo's
//                        channel-0 Direct (ChatTypeEnum.cs 30-42); source 2 is
//                        ChatSourceType.Object and audible 1 is
//                        ChatAudibleLevel.Fully in all of them.
//   packet <seat> <hex>  the datagram the pin's LLClientView.SendChatMessage
//                        puts on the wire for that seat's call beside it, read
//                        back off a loopback socket exactly as
//                        whisper-say-shout.txt's are. Every viewer call has
//                        one, so a seat's packets are its whole delivery.
//   heard <listener> <channel> <hex name> <hex key> <hex message>
//                        one listen event the listener's script was posted,
//                        its arguments as the pin delivered them. A listener
//                        with no heard row under a section heard nothing there,
//                        which is the channel, the range and the addressed-
//                        destination evidence.
//   cut <label> in <bytes> <sha> out <bytes> <sha>
//                        one CapCharacters case: the input's length and digest
//                        and the text the pin's cut left, by length and
//                        digest. The long inputs are not carried as text; the
//                        row's compare builds the same literal and proves it
//                        with the input digest.
//   quiet <section>      the section delivered nothing at all: no chat line, no
//                        viewer call and no listen event on any listener this
//                        run holds. Every refusal the row names that delivers
//                        nothing has one of these, so a refusal that started
//                        delivering would show up as a missing row rather than
//                        an absent one.
//   queue <n>            every listener's pending-event count at the end.
//
// The fourteen sections and what each one tells apart:
//
//   region0         llRegionSay on channel 0: the refusal is a Say chat line on
//                   DEBUG_CHANNEL, the owner's viewer is told it at type 6, and
//                   the DEBUG_CHANNEL listener 187 m out hears nothing, because
//                   ShoutError speaks the say type and the say range is 20 m.
//   regionchannel   llRegionSay on channel 7: one Region line, no viewer at all
//                   (the module returns at 192 before it delivers) and both the
//                   1.5 m and the 227 m listeners hear it, the region's reach
//                   being the whole region.
//   regiondebug     llRegionSay on DEBUG_CHANNEL: one Region line, the owner's
//                   viewer at type 6, and the 187 m listener hearing it — the
//                   same channel the refusal above went out on, at the spoken
//                   type's infinite reach rather than the say's 20 m.
//   regioncut       the five CapCharacters cases, from a prim 200 m out on a
//                   channel no viewer answers, so the section carries cut rows,
//                   the digests of each, and the five lines one listener on that
//                   channel heard: the cut text is the delivered text, because
//                   the pin's PostListenEvent copies the message with no byte
//                   cap (PhloxListenManager.cs 751-789) and the 1026-byte
//                   emoji-fit case is longer than the 1024-byte cut every other
//                   chat call in the file takes.
//   saytodebug      llRegionSayTo on DEBUG_CHANNEL: the refusal
//                   "Cannot use llRegionSayTo() on DEBUG_CHANNEL." is a Say line
//                   on DEBUG_CHANNEL like region0's, and the DEBUG_CHANNEL
//                   listener 141 m from this section's speaker hears nothing for
//                   the same reason — ShoutError speaks the say type, and the
//                   say range is 20 m however far the listener stands.
//   saytonull       llRegionSayTo(NULL_KEY, ...): 1649's targetId == Zero arm,
//                   nothing delivered and no sleep taken either.
//   saytobad        llRegionSayTo("not-a-uuid", ...): the parse arm of 1649.
//                   The pinned LSL compiler takes a non-UUID string literal for
//                   a key parameter: fixtures/script-oracle/
//                   instant-message-bad-key.lsl is the same shape — a `key`
//                   parameter given `"not-a-key"` — and its recording's
//                   `bad-key` section carries `wake 2000` and `run-state
//                   Sleeping`, which is llInstantMessage's own ScriptSleep(2000)
//                   at 1680 — the sleep runs before the parse at 1681 — so that
//                   call compiled and ran rather than failing to compile. This
//                   set measures the same question for llRegionSayTo's own key
//                   parameter, and records what the pin's body does with the
//                   string the compiler hands it.
//   saytoavatar     llRegionSayTo on channel 0 to a ROOT avatar: one Direct
//                   viewer call at type 9 with the prim as both the source and
//                   the owner id, no chat line, and none of the three channel-0
//                   listeners hearing it, because the destination is an avatar
//                   and not their prim or their avatar.
//   saytochild      the same call to an avatar the scene holds as a CHILD agent:
//                   1653's `!sp.IsChildAgent` refuses the viewer, so not one
//                   byte reaches the seat, while the addressed line still goes
//                   out to the listens and the attachment worn by that child is
//                   the one that hears it. This is the section that pairs with
//                   ownerpresent, and the pair is the row's sharpest evidence.
//   saytoprim       llRegionSayTo on channel 7 to another prim: no viewer, and
//                   only the destination prim's listen hears it.
//   saytoattachment llRegionSayTo on channel 7 to an avatar: DestIdMatches'
//                   second arm admits the attachment that avatar wears and
//                   refuses a plain prim's, so exactly one of the two hears it.
//   ownerpresent    llOwnerSay from a prim whose owner is the CHILD seat: the
//                   pin's presence test has no IsChildAgent arm, so the child IS
//                   served, at type 8, with no chat line and no listen.
//   ownerabsent     llOwnerSay from a prim whose OwnerID no presence carries:
//                   GetScenePresence answers null, 1600's `sp?.` sends nothing,
//                   and the sleep still happens (1604's comment).
//   ownergroup      the same from a group-owned prim, whose OwnerID is the group.
//
// Three of the regioncut cases decide between the pin's two cuts, and the
// recording carries them because they are the row's sharpest evidence.
// CapCharacters counts UTF-16 code units and CapChatBytes counts UTF-8 bytes
// (1585-1591 against 1573-1582), so 1022 ASCII characters and one supplementary
// character (U+1F600) is 1024 code units and 1026 UTF-8 bytes: the region say
// carries all of it, and a byte cut — the cut llRegionSayTo takes and every
// other chat call in the file takes — would leave 1022 ASCII. 1023 ASCII and the
// same pair puts the cut on the pair's high half, and the pin backs one code
// unit off, dropping the pair whole. And a lone high surrogate between two ASCII
// characters is what the engine hands over as one UTF-16 unit: the cut leaves it
// alone at three units, and the pin's encoder writes it as U+FFFD's three bytes,
// so the case's five bytes are 61 efbfbd 62 and not the nine a raw three-byte
// form would expand to. The lone half is written into the source the way
// whisper-say-shout.txt's lone section writes it — sliced out of the pair with
// the pin's own llGetSubString range rule — because a bare unpaired unit in an
// LSL literal is a shape nothing else in the oracle compiles.
//
// All fourteen sections' scripts are persisted beside the recording, one file
// per section — `region-say-owner-say-<section>.lsl`, in the order the sections
// ran — so the replay in crates/ferroan-client/src/chat.rs runs the source the
// pin compiled through Ferroan's own bindings and not a copy of it, and
// `verify` re-hashes every one of them with the recording. The cut section's is
// the one whose text is not recoverable from the rows: its five literals run to
// 1027 bytes and its lone half is sliced out of the pair with the pin's own
// range rule. The other thirteen are one call each, and `saytobad`'s is the one
// the compiler's reading of a malformed key literal turns on.
//
// Every identifier in this file carries the set's own prefix: the oracle's
// sets are all one partial class, and docs/found/Q364.md records the CS0102
// two sets made by sharing an identifier name.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class RegionSayOwnerSaySet : RecordingSet
    {
        /// <summary>
        /// Every section's script, in the order the sections ran, collected by
        /// the run as it rez'd each speaker.
        /// </summary>
        private readonly List<(string Name, string Text)> m_scripts = new();

        public override string Name => "region-say-owner-say";

        public override string Record(string revision, bool yengine)
        {
            m_scripts.Clear();
            return RunRegionSayOwnerSay(revision, yengine, m_scripts);
        }

        // The fourteen scripts the pin ran, one per section, persisted beside
        // the recording so the replay in crates/ferroan-client/src/chat.rs runs
        // the very text the engine compiled and not a copy of it (Q364's shape,
        // and the norm of the tool's sets: 84 of the 89 list their inputs).
        public override IEnumerable<(string Name, string Text)> Inputs => m_scripts;
    }

    // ── The set's own ids, names and seats ───────────────────────────────────

    // The speaking prims, one per section that speaks. Every one is clear of
    // every seat in the run except where a section needs a listener beside it.
    private static readonly UUID RsoRegionZeroId = new("00000000-0000-0000-0000-00000000a361");
    private static readonly UUID RsoRegionChannelId = new("00000000-0000-0000-0000-00000000a362");
    private static readonly UUID RsoRegionDebugId = new("00000000-0000-0000-0000-00000000a363");
    private static readonly UUID RsoCutId = new("00000000-0000-0000-0000-00000000a364");
    private static readonly UUID RsoSayToDebugId = new("00000000-0000-0000-0000-00000000a365");
    private static readonly UUID RsoSayToNullId = new("00000000-0000-0000-0000-00000000a366");
    private static readonly UUID RsoSayToBadId = new("00000000-0000-0000-0000-00000000a367");
    private static readonly UUID RsoSayToAvatarId = new("00000000-0000-0000-0000-00000000a368");
    private static readonly UUID RsoSayToChildId = new("00000000-0000-0000-0000-00000000a369");
    private static readonly UUID RsoSayToPrimId = new("00000000-0000-0000-0000-00000000a36a");
    private static readonly UUID RsoSayToWearId = new("00000000-0000-0000-0000-00000000a36b");
    private static readonly UUID RsoOwnerPresentId = new("00000000-0000-0000-0000-00000000a36c");
    private static readonly UUID RsoOwnerAbsentId = new("00000000-0000-0000-0000-00000000a36d");
    private static readonly UUID RsoOwnerGroupId = new("00000000-0000-0000-0000-00000000a36e");

    // The listening prims: two on the region-say channel, one on DEBUG_CHANNEL
    // far past even the shout's range, three on channel 0 (one plain, one the
    // child avatar's attachment and one plain beside it), three more on the
    // llRegionSayTo channel (the destination prim, the destination avatar's
    // attachment and a plain prim beside it), and one on the cut section's own
    // channel, which is what makes the cut rows a delivery and not only a cut.
    private static readonly UUID RsoNearListenerId = new("00000000-0000-0000-0000-00000000a371");
    private static readonly UUID RsoFarListenerId = new("00000000-0000-0000-0000-00000000a372");
    private static readonly UUID RsoDebugListenerId = new("00000000-0000-0000-0000-00000000a373");
    private static readonly UUID RsoDirectListenerId = new("00000000-0000-0000-0000-00000000a374");
    private static readonly UUID RsoKidWornId = new("00000000-0000-0000-0000-00000000a375");
    private static readonly UUID RsoKidPlainId = new("00000000-0000-0000-0000-00000000a376");
    private static readonly UUID RsoOtherListenerId = new("00000000-0000-0000-0000-00000000a377");
    private static readonly UUID RsoWearWornId = new("00000000-0000-0000-0000-00000000a378");
    private static readonly UUID RsoWearPlainId = new("00000000-0000-0000-0000-00000000a379");
    private static readonly UUID RsoCutListenerId = new("00000000-0000-0000-0000-00000000a37a");

    private const string RsoRegionZeroName = "RsoRegionZero";
    private const string RsoRegionChannelName = "RsoRegionChannel";
    private const string RsoRegionDebugName = "RsoRegionDebug";
    private const string RsoCutName = "RsoCut";
    private const string RsoSayToDebugName = "RsoSayToDebug";
    private const string RsoSayToNullName = "RsoSayToNull";
    private const string RsoSayToBadName = "RsoSayToBad";
    private const string RsoSayToAvatarName = "RsoSayToAvatar";
    private const string RsoSayToChildName = "RsoSayToChild";
    private const string RsoSayToPrimName = "RsoSayToPrim";
    private const string RsoSayToWearName = "RsoSayToWear";
    private const string RsoOwnerPresentName = "RsoOwnerPresent";
    private const string RsoOwnerAbsentName = "RsoOwnerAbsent";
    private const string RsoOwnerGroupName = "RsoOwnerGroup";
    private const string RsoNearListenerName = "RsoNearListener";
    private const string RsoFarListenerName = "RsoFarListener";
    private const string RsoDebugListenerName = "RsoDebugListener";
    private const string RsoDirectListenerName = "RsoDirectListener";
    private const string RsoKidWornName = "RsoKidWorn";
    private const string RsoKidPlainName = "RsoKidPlain";
    private const string RsoOtherListenerName = "RsoOtherListener";
    private const string RsoWearWornName = "RsoWearWorn";
    private const string RsoWearPlainName = "RsoWearPlain";
    private const string RsoCutListenerName = "RsoCutListener";

    // The region-say sections' speaker, and the three positions whose evidence
    // is a cut or a reach rather than a distance: the cut prim 200 m out on a
    // channel of its own, and the llRegionSayTo and llOwnerSay speakers clear of
    // every seat, so no section's viewer evidence depends on a distance.
    private static readonly Vector3 RsoSpeakerAt = new(12.5f, 40f, 23f);
    private static readonly Vector3 RsoCutAt = new(200f, 200f, 23f);
    private static readonly Vector3 RsoSayToAt = new(60f, 60f, 23f);
    private static readonly Vector3 RsoOwnerAt = new(90f, 90f, 23f);

    // The seats. `own` is the seated root avatar every region-say speaker is
    // owned by, and the owner-only debug rule keeps (ChatModule.cs 289-291);
    // `bye` is a second root avatar a metre from it that no owner-only line may
    // reach; `kid` is an avatar the scene holds as a child agent, which
    // llRegionSayTo's channel-0 test refuses (1653) and llOwnerSay's presence
    // test does not; `wear` is the avatar the saytoattachment section's
    // attachment is worn by, which is the destination DestIdMatches' second arm
    // compares (PhloxListenManager.cs 594-595). `absent` owns no seat at all,
    // `group` is a group id no presence carries, and `plain` owns the prims that
    // are not the destination of the section they sit in.
    private static readonly RsoSeat RsoOwnSeat =
        new("own", new("00000000-0000-0000-0000-00000000b361"), new(23.5f, 141f, 23f), Root: true);
    private static readonly RsoSeat RsoByeSeat =
        new("bye", new("00000000-0000-0000-0000-00000000b362"), new(24.5f, 141f, 23f), Root: true);
    private static readonly RsoSeat RsoKidSeat =
        new("kid", new("00000000-0000-0000-0000-00000000b363"), new(160f, 141f, 23f), Root: false);
    private static readonly RsoSeat RsoWearSeat =
        new("wear", new("00000000-0000-0000-0000-00000000b364"), new(30f, 30f, 23f), Root: true);
    private static readonly UUID RsoPlainId = new("00000000-0000-0000-0000-00000000b365");
    private static readonly UUID RsoAbsentId = new("00000000-0000-0000-0000-00000000d365");
    private static readonly UUID RsoGroupId = new("00000000-0000-0000-0000-00000000c365");

    private static readonly RsoSeat[] RsoAllSeats = { RsoOwnSeat, RsoByeSeat, RsoKidSeat, RsoWearSeat };

    // The listeners' positions. The far one and the debug one stand past every
    // chat range the engine knows, so a section where either hears is a section
    // with no range at all; the plain prims stand beside the attachment each is
    // meant to be told apart from.
    private static readonly Vector3 RsoNearAt = new(14f, 40f, 23f);
    private static readonly Vector3 RsoFarAt = new(240f, 40f, 23f);
    private static readonly Vector3 RsoDebugAt = new(200f, 40f, 23f);
    private static readonly Vector3 RsoDirectAt = new(62f, 60f, 23f);
    private static readonly Vector3 RsoKidWornAt = new(161f, 141f, 23f);
    private static readonly Vector3 RsoKidPlainAt = new(163f, 141f, 23f);
    private static readonly Vector3 RsoOtherAt = new(70f, 70f, 23f);
    private static readonly Vector3 RsoWearWornAt = new(31f, 30f, 23f);
    private static readonly Vector3 RsoWearPlainAt = new(33f, 30f, 23f);
    // Beside the cut speaker, 2 m from it. The cut section's channel is a region
    // channel and a region's reach is the whole region, so this distance is not
    // evidence; it is here so the row says where the listener stands.
    private static readonly Vector3 RsoCutListenerAt = new(202f, 200f, 23f);

    // DEBUG_CHANNEL, ChatModule.cs 44's own copy of it: the channel the pin's
    // two refusals shout on and the channel the region-say sections' third
    // speaker uses.
    private const int RsoDebugChannel = 2147483647;

    // The channel the region-say and llRegionSayTo listeners share: not 0 and
    // not DEBUG_CHANNEL, so the chat module returns before it delivers to any
    // viewer (ChatModule.cs 192) and only the addressed listens answer.
    private const int RsoListenChannel = 7;

    // The cut section's channel: not 0 and not DEBUG_CHANNEL, so the chat module
    // returns before it delivers to any viewer (ChatModule.cs 192) and the only
    // delivery in the section is the listen below. It is no longer a channel no
    // listener uses — one listen of its own hears the cuts, which is the point.
    private const int RsoCutChannel = 8;

    /// <summary>The pin's <c>MaxRegionSayCharacters</c> (LSLSystemAPI.cs 1564).</summary>
    private const int RsoCapCharacters = 1024;

    /// <summary>
    /// U+1F600 and its high half, written as escapes so this source file's own
    /// code page cannot change the text (the hash set's literals are written the
    /// same way, Q590).
    /// </summary>
    private const string RsoEmoji = "😀";
    private const string RsoEmojiHigh = "\uD83D";

    /// <summary>`times` copies of `text` joined, for the over-cap literals.</summary>
    private static string RsoRepeat(string text, int times)
        => string.Concat(Enumerable.Repeat(text, times));

    /// <summary>
    /// The cut section's cases: each the label its <c>cut</c> row carries, the
    /// .NET text it puts through the call, and the LSL expression that produces
    /// it — null where the text is the literal itself. The first four are
    /// literals; the lone half is sliced out of the pair with the pin's own
    /// <c>llGetSubString</c> range rule, the way whisper-say-shout.txt's lone
    /// section writes it.
    /// </summary>
    private static readonly (string Label, string Text, string? Expr)[] RsoCutCases =
    {
        // 1024 ASCII code units: at the cap, and unchanged.
        ("exact", RsoRepeat("a", 1024), null),
        // One code unit over: cut to 1024.
        ("over", RsoRepeat("a", 1025), null),
        // 1022 ASCII and one supplementary character: 1024 code units and 1026
        // UTF-8 bytes. CapCharacters keeps all of it; CapChatBytes, the cut the
        // other four chat calls take, would keep 1022 ASCII.
        ("emoji-fit", RsoRepeat("a", 1022) + RsoEmoji, null),
        // 1023 ASCII and the same pair: the cut lands on its high half, and the
        // pin backs one code unit off, dropping the pair whole.
        ("emoji-split", RsoRepeat("a", 1023) + RsoEmoji, null),
        // A lone high half between two ASCII characters. The pin's string holds
        // one unit and its encoder writes U+FFFD's three bytes.
        ("lone-half", "a" + RsoEmojiHigh + "b",
            "\"a\" + llGetSubString(\"" + RsoEmoji + "\", 0, 0) + \"b\""),
    };

    private static string RunRegionSayOwnerSay(
        string revision, bool yengine, List<(string Name, string Text)> scripts)
    {
        using var h = new SchedulerHarness(
            cfg =>
            {
                cfg.AddConfig("Chat");
                ShippedListenCaps(cfg);
            },
            withYEngine: yengine);
        RequireEngines(h, yengine);

        var world = new RsoWorld(h, scripts);

        // Subscribed before the chat module, so the hook sees the type the
        // script spoke: ChatModule rewrites object chat on DEBUG_CHANNEL to
        // DebugChannel in place (212), and SetupSceneModules below subscribes
        // the module. The engine's own listen manager subscribed before both
        // (PhloxEngine.cs 447), so it reads the spoken type as well.
        h.Scene.EventManager.OnChatFromWorld += (sender, chat) =>
        {
            lock (world.Lines)
            {
                world.Lines.Add(new RsoLine(
                    RsoKind(chat.Type), chat.Channel, chat.Position, chat.From ?? string.Empty,
                    chat.SenderUUID, RsoSenderOwner(chat.SenderObject), chat.Message ?? string.Empty));
            }
        };
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        PhloxListenManager listen = h.Engine.ListenManager;
        RequireShippedCaps(listen);

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "caps per-script " + listen.MaxListensPerScript
             + " per-region " + listen.MaxListensPerRegion
             + " rate " + listen.MaxListenEventsPerSecond);
        Line(sb, "ranges whisper " + Distance(h.Engine, "m_WhisperDistance")
             + " say " + Distance(h.Engine, "m_SayDistance")
             + " shout " + Distance(h.Engine, "m_ShoutDistance"));
        Line(sb, "debug " + RsoDebugChannel);
        // Every seat, seated once for the whole run: a section with no viewer
        // line below it is a section the pin told nobody.
        world.Seat(sb);

        // ── llRegionSay ──────────────────────────────────────────────────────

        // The DEBUG_CHANNEL listener, 187.5 m from every speaker below and so
        // past even the shout's range: what it hears and what it does not is the
        // spoken type's reach, read off the engine's own numbers above.
        world.Listener(RsoDebugListenerName, RsoDebugListenerId, RsoDebugAt, RsoPlainId, worn: null, RsoDebugChannel);

        // Channel 0 is the refusal: one Say chat line on DEBUG_CHANNEL, the
        // owner's one packet at type 6, and the far listener silent, because the
        // refusal speaks the say type at the say's range.
        var region0 = world.Begin(sb, "region0", RsoRegionZeroName, RsoRegionZeroId, RsoSpeakerAt, RsoOwnSeat.Id);
        region0.DeclareListener(RsoDebugListenerName);
        region0.Speak("llRegionSay(0, \"rso channel zero\");");
        region0.AppendLines(1);
        region0.AppendViewers();
        region0.AppendPackets();
        region0.AppendHeard(RsoDebugListenerName);
        Require(region0.ViewerDelta() == 1,
            "the channel-0 refusal reached " + region0.ViewerDelta() + " viewers, not the owner's one");
        Require(region0.SettleHeard(RsoDebugListenerName) == 0,
            "the channel-0 refusal reached the DEBUG_CHANNEL listener "
            + (int)Vector3.Distance(RsoDebugAt, RsoSpeakerAt) + " m out, and ShoutError speaks the say type at "
            + Distance(h.Engine, "m_SayDistance") + " m");
        region0.End();

        // A private channel: the line reaches the whole region and no viewer.
        world.Listener(RsoNearListenerName, RsoNearListenerId, RsoNearAt, RsoPlainId, worn: null, RsoListenChannel);
        world.Listener(RsoFarListenerName, RsoFarListenerId, RsoFarAt, RsoPlainId, worn: null, RsoListenChannel);
        var regionChannel = world.Begin(
            sb, "regionchannel", RsoRegionChannelName, RsoRegionChannelId, RsoSpeakerAt, RsoOwnSeat.Id);
        regionChannel.DeclareListener(RsoNearListenerName);
        regionChannel.DeclareListener(RsoFarListenerName);
        regionChannel.Speak("llRegionSay(" + RsoListenChannel + ", \"rso region say\");");
        regionChannel.AppendLines(1);
        Require(regionChannel.PumpHeard(RsoNearListenerName, 1),
            "the near listener heard " + regionChannel.HeardDelta(RsoNearListenerName) + " region says, not one");
        Require(regionChannel.PumpHeard(RsoFarListenerName, 1),
            "the far listener heard " + regionChannel.HeardDelta(RsoFarListenerName)
            + " region says, and the pin's region range is the whole region");
        regionChannel.AppendHeard(RsoNearListenerName);
        regionChannel.AppendHeard(RsoFarListenerName);
        Require(regionChannel.ViewerDelta() == 0,
            "a private-channel region say reached " + regionChannel.ViewerDelta()
            + " viewers, and the pin's chat module returns before it delivers");
        regionChannel.End();

        // DEBUG_CHANNEL: the module rewrites the type to 6 and keeps the
        // speaking part's owner's alone, and the far listener hears the spoken
        // region type at the whole region's reach.
        var regionDebug = world.Begin(
            sb, "regiondebug", RsoRegionDebugName, RsoRegionDebugId, RsoSpeakerAt, RsoOwnSeat.Id);
        regionDebug.Speak("llRegionSay(" + RsoDebugChannel + ", \"rso debug region say\");");
        regionDebug.AppendLines(1);
        regionDebug.AppendViewers();
        regionDebug.AppendPackets();
        Require(regionDebug.PumpHeard(RsoDebugListenerName, 1),
            "the DEBUG_CHANNEL listener heard " + regionDebug.HeardDelta(RsoDebugListenerName)
            + " debug region says, not one, and the spoken type's reach is the whole region rather than the say's");
        regionDebug.AppendHeard(RsoDebugListenerName);
        Require(regionDebug.ViewerDelta() == 1,
            "the debug region say reached " + regionDebug.ViewerDelta() + " viewers, not the owner's one");
        regionDebug.End();

        // The five cuts. The speaker stands 200 m out on channel 8, so no seat is
        // in the section's path and its viewer evidence is nothing. The delivery
        // evidence is the one listener on that channel: the chat module returns
        // before it delivers on a channel that is neither 0 nor DEBUG_CHANNEL
        // (ChatModule.cs 192), so the listen IS the delivery, and the pin's
        // PostListenEvent copies the message with no byte cap
        // (PhloxListenManager.cs 751-789). The emoji-fit case is 1026 UTF-8 bytes
        // — longer than the 1024-byte cut every other chat call in this file takes
        // and shorter than the 3072 bytes the densest CapCharacters result holds —
        // so a Ferroan bound set at the object-chat cut drops it and keeps the
        // other four, and this section is where that shows.
        world.Listener(RsoCutListenerName, RsoCutListenerId, RsoCutListenerAt, RsoPlainId, worn: null, RsoCutChannel);
        var cut = world.Begin(sb, "regioncut", RsoCutName, RsoCutId, RsoCutAt, RsoOwnSeat.Id);
        cut.DeclareListener(RsoCutListenerName);
        cut.SpeakScript(RsoCutScript());
        RsoLine[] cutLines = cut.LinesFrom(RsoCutId);
        Require(cutLines.Length == RsoCutCases.Length,
            "the cut section raised " + cutLines.Length + " chat lines, not " + RsoCutCases.Length);
        for (int i = 0; i < RsoCutCases.Length; i++)
        {
            (string Label, string Text, _) = RsoCutCases[i];
            RsoLine line = cutLines[i];
            string expected = RsoExpectedCut(Text);
            Require(line.Kind == "region" && line.Channel == RsoCutChannel,
                "the " + Label + " cut line is a " + line.Kind + " on " + line.Channel
                + ", not a region on " + RsoCutChannel);
            Require(line.Message == expected,
                "the " + Label + " cut left " + line.Message.Length + " code units, not the "
                + expected.Length + " the pin's CapCharacters leaves");
            Line(sb, "cut " + Label
                 + " in " + Encoding.UTF8.GetByteCount(Text) + " " + RsoSha(Text)
                 + " out " + Encoding.UTF8.GetByteCount(line.Message) + " " + RsoSha(line.Message));
        }
        Require(cut.ViewerDelta() == 0, "the cut section reached a viewer");
        Require(cut.PumpHeard(RsoCutListenerName, RsoCutCases.Length),
            "the cut channel's listener heard " + cut.HeardDelta(RsoCutListenerName) + " of the "
            + RsoCutCases.Length + " cut lines, and a region say reaches every listen on its channel "
            + "with no byte cap on the text the pin posts");
        cut.AppendHeard(RsoCutListenerName);
        foreach (string name in world.Names())
        {
            if (name == RsoCutListenerName)
            {
                continue;
            }
            Require(cut.SettleHeard(name) == 0,
                "the cut section's line reached the " + name + " listener, and the cut channel is its own");
        }
        cut.End();

        // ── llRegionSayTo ────────────────────────────────────────────────────

        // DEBUG_CHANNEL is a refusal like channel 0's, and the far listener is
        // silent for the same reason: the refusal speaks the say type.
        var sayToDebug = world.Begin(
            sb, "saytodebug", RsoSayToDebugName, RsoSayToDebugId, RsoSayToAt, RsoOwnSeat.Id);
        sayToDebug.Speak("llRegionSayTo(\"" + RsoOwnSeat.Id + "\", " + RsoDebugChannel + ", \"rso debug sayto\");");
        sayToDebug.AppendLines(1);
        sayToDebug.AppendViewers();
        sayToDebug.AppendPackets();
        Require(sayToDebug.SettleHeard(RsoDebugListenerName) == 0,
            "the DEBUG_CHANNEL refusal reached the listener "
            + (int)Vector3.Distance(RsoDebugAt, RsoSayToAt) + " m out, and ShoutError speaks the say type at "
            + Distance(h.Engine, "m_SayDistance") + " m");
        Require(sayToDebug.ViewerDelta() == 1,
            "the DEBUG_CHANNEL refusal reached " + sayToDebug.ViewerDelta() + " viewers, not the owner's one");
        sayToDebug.End();

        // NULL_KEY and a key that does not parse: 1649's two arms, both of which
        // return with nothing sent and no sleep taken.
        world.Quiet(sb, "saytonull", RsoSayToNullName, RsoSayToNullId, RsoSayToAt, RsoOwnSeat.Id,
            "llRegionSayTo(NULL_KEY, " + RsoListenChannel + ", \"rso null sayto\");");
        world.Quiet(sb, "saytobad", RsoSayToBadName, RsoSayToBadId, RsoSayToAt, RsoOwnSeat.Id,
            "llRegionSayTo(\"not-a-uuid\", " + RsoListenChannel + ", \"rso bad sayto\");");

        // Channel 0 to a present root avatar: the Direct packet, the prim as
        // both the source and the owner id, no chat line, and no listen, because
        // the destination is an avatar and not any of the three prims listening.
        world.Listener(RsoDirectListenerName, RsoDirectListenerId, RsoDirectAt, RsoPlainId, worn: null, 0);
        world.Listener(RsoKidWornName, RsoKidWornId, RsoKidWornAt, RsoKidSeat.Id, RsoKidSeat.Id, 0);
        world.Listener(RsoKidPlainName, RsoKidPlainId, RsoKidPlainAt, RsoPlainId, worn: null, 0);
        var sayToAvatar = world.Begin(
            sb, "saytoavatar", RsoSayToAvatarName, RsoSayToAvatarId, RsoSayToAt, RsoOwnSeat.Id);
        sayToAvatar.DeclareListener(RsoDirectListenerName);
        sayToAvatar.DeclareListener(RsoKidWornName);
        sayToAvatar.DeclareListener(RsoKidPlainName);
        sayToAvatar.Speak("llRegionSayTo(\"" + RsoOwnSeat.Id + "\", 0, \"rso direct to an avatar\");");
        sayToAvatar.RequireNoLines();
        foreach (string name in new[] { RsoDirectListenerName, RsoKidWornName, RsoKidPlainName })
            Require(sayToAvatar.SettleHeard(name) == 0,
                "a channel-0 listen heard a chat addressed to an avatar and not to its prim or its attachment");
        sayToAvatar.AppendViewers();
        sayToAvatar.AppendPackets();
        Require(sayToAvatar.ViewerDelta() == 1,
            "the Direct chat reached " + sayToAvatar.ViewerDelta() + " viewers, not the destination's one");
        sayToAvatar.End();

        // The same call to an avatar the scene holds as a child agent: 1653's
        // `!sp.IsChildAgent` refuses the viewer, and nothing else about the call
        // differs — the addressed line still goes out to the listens, and the
        // attachment that child wears is the one that hears it.
        var sayToChild = world.Begin(
            sb, "saytochild", RsoSayToChildName, RsoSayToChildId, RsoSayToAt, RsoOwnSeat.Id);
        sayToChild.Speak("llRegionSayTo(\"" + RsoKidSeat.Id + "\", 0, \"rso direct to a child\");");
        sayToChild.RequireNoLines();
        Require(sayToChild.PumpHeard(RsoKidWornName, 1),
            "the attachment worn by the child avatar heard " + sayToChild.HeardDelta(RsoKidWornName)
            + " addressed chats, not one, and the pin's DeliverChat ran on a channel-0 send");
        sayToChild.AppendHeard(RsoKidWornName);
        Require(sayToChild.SettleHeard(RsoDirectListenerName) == 0
                && sayToChild.SettleHeard(RsoKidPlainName) == 0,
            "a plain channel-0 prim heard a chat addressed to another avatar");
        Require(sayToChild.ViewerDelta() == 0,
            "the Direct chat reached " + sayToChild.ViewerDelta() + " viewers, and the pin tests "
            + "!sp.IsChildAgent at 1653");
        sayToChild.End();

        // A private channel to another prim: no viewer, and only the
        // destination prim's listen hears.
        world.Listener(RsoOtherListenerName, RsoOtherListenerId, RsoOtherAt, RsoPlainId, worn: null, RsoListenChannel);
        var sayToPrim = world.Begin(
            sb, "saytoprim", RsoSayToPrimName, RsoSayToPrimId, RsoSayToAt, RsoOwnSeat.Id);
        sayToPrim.DeclareListener(RsoOtherListenerName);
        sayToPrim.Speak("llRegionSayTo(\"" + RsoOtherListenerId + "\", " + RsoListenChannel
                        + ", \"rso direct to a prim\");");
        sayToPrim.RequireNoLines();
        Require(sayToPrim.PumpHeard(RsoOtherListenerName, 1),
            "the destination prim's listen heard " + sayToPrim.HeardDelta(RsoOtherListenerName)
            + " addressed chats, not one");
        sayToPrim.AppendHeard(RsoOtherListenerName);
        foreach (string name in new[] { RsoNearListenerName, RsoFarListenerName, RsoDirectListenerName, RsoKidWornName })
            Require(sayToPrim.SettleHeard(name) == 0,
                "the " + name + " listener heard a chat addressed to another prim");
        Require(sayToPrim.ViewerDelta() == 0, "the Direct chat to a prim reached a viewer");
        sayToPrim.End();

        // The same call to an avatar whose attachment is the destination's:
        // DestIdMatches' second arm (PhloxListenManager.cs 594-595) admits the
        // attachment's listen and refuses a plain prim's.
        world.Listener(RsoWearWornName, RsoWearWornId, RsoWearWornAt, RsoWearSeat.Id, RsoWearSeat.Id, RsoListenChannel);
        world.Listener(RsoWearPlainName, RsoWearPlainId, RsoWearPlainAt, RsoPlainId, worn: null, RsoListenChannel);
        var sayToWear = world.Begin(
            sb, "saytoattachment", RsoSayToWearName, RsoSayToWearId, RsoSayToAt, RsoOwnSeat.Id);
        sayToWear.DeclareListener(RsoWearWornName);
        sayToWear.DeclareListener(RsoWearPlainName);
        sayToWear.Speak("llRegionSayTo(\"" + RsoWearSeat.Id + "\", " + RsoListenChannel
                        + ", \"rso direct to an attachment\");");
        sayToWear.RequireNoLines();
        Require(sayToWear.PumpHeard(RsoWearWornName, 1),
            "the attachment of the destination avatar heard " + sayToWear.HeardDelta(RsoWearWornName)
            + " addressed chats, not one");
        sayToWear.AppendHeard(RsoWearWornName);
        Require(sayToWear.SettleHeard(RsoWearPlainName) == 0,
            "a plain prim heard an addressed chat to another avatar's attachment");
        foreach (string name in new[] { RsoNearListenerName, RsoFarListenerName, RsoOtherListenerName })
            Require(sayToWear.SettleHeard(name) == 0,
                "the " + name + " listener heard a chat addressed to an avatar and not to its own prim");
        Require(sayToWear.ViewerDelta() == 0, "the Direct chat to an attachment reached a viewer");
        sayToWear.End();

        // ── llOwnerSay ───────────────────────────────────────────────────────

        // The owner present, and present as a child agent: the pin's presence
        // test has no IsChildAgent arm, so the child is served at type 8 with no
        // chat line and no listen.
        var ownerPresent = world.Begin(
            sb, "ownerpresent", RsoOwnerPresentName, RsoOwnerPresentId, RsoOwnerAt, RsoKidSeat.Id);
        ownerPresent.Speak("llOwnerSay(\"rso owner say\");");
        ownerPresent.RequireNoLines();
        ownerPresent.AppendViewers();
        ownerPresent.AppendPackets();
        Require(ownerPresent.ViewerDelta() == 1,
            "the owner say reached " + ownerPresent.ViewerDelta() + " viewers, not the owner's one");
        Require(ownerPresent.SettleHeard(RsoDirectListenerName) == 0, "a listen heard an owner say");
        ownerPresent.End();

        // The owner absent: an id no presence carries, so GetScenePresence
        // answers null and 1600's `sp?.` sends nothing. The sleep still happens.
        world.Quiet(sb, "ownerabsent", RsoOwnerAbsentName, RsoOwnerAbsentId, RsoOwnerAt, RsoAbsentId,
            "llOwnerSay(\"rso owner absent\");");

        // The group-owned prim: its OwnerID is the group, no presence carries
        // the group, and the row names this case.
        world.Quiet(sb, "ownergroup", RsoOwnerGroupName, RsoOwnerGroupId, RsoOwnerAt, RsoGroupId,
            "llOwnerSay(\"rso owner group\");");

        int queued = 0;
        foreach (string name in world.Names())
            queued += world.Tap(name).Queue().Count;
        Line(sb, "queue " + queued);
        foreach (UUID item in world.Speakers())
            Require(RsoWaiting(h, item), "a speaker is " + h.RunStateOf(item));
        return sb.ToString();
    }

    // ── The run's state ──────────────────────────────────────────────────────

    /// <summary>
    /// One seat: the name the file carries, the presence's uuid, where it stands
    /// and whether the run seats it a root agent.
    /// </summary>
    internal sealed record RsoSeat(string Name, UUID Id, Vector3 At, bool Root);

    /// <summary>One chat line as the scene raised it.</summary>
    internal sealed record RsoLine(
        string Kind, int Channel, Vector3 At, string From, UUID Sender, UUID Owner, string Message);

    /// <summary>
    /// One seated viewer, the child flag its presence reads back and the
    /// SendChatMessage calls it took.
    /// </summary>
    private sealed class RsoRig
    {
        public required RsoSeat Seat { get; init; }
        public required bool Child { get; init; }
        public required List<ChatCall> Calls { get; init; }

        public static RsoRig Of(SchedulerHarness h, RsoSeat seat)
        {
            TestClient client = seat.Root ? RsoRootViewer(h, seat) : RsoChildViewer(h, seat);
            ScenePresence presence = h.Scene.GetScenePresence(seat.Id);
            if (presence == null)
                throw new InvalidOperationException("the harness did not seat " + seat.Name);
            // The flag the seat row carries is read back here, and the sections
            // below are only evidence if it is the one they claim: the child
            // seat must be a child for llRegionSayTo's 1653 test to refuse it
            // and for llOwnerSay's missing test to serve it.
            Require(presence.IsChildAgent == !seat.Root,
                "the " + seat.Name + " seat reads IsChildAgent " + presence.IsChildAgent + ", not " + !seat.Root);
            var calls = new List<ChatCall>();
            client.OnReceivedChatMessage += (m, t, p, n, f, o, s, a) =>
            {
                lock (calls) calls.Add(new ChatCall(m, t, p, n, f, o, s, a));
            };
            return new RsoRig { Seat = seat, Child = presence.IsChildAgent, Calls = calls };
        }
    }

    /// <summary>
    /// A viewer whose presence reads root. <c>SceneHelpers.AddScenePresence</c>
    /// runs the arrival's promotion (<c>CompleteMovement</c> →
    /// <c>MakeRootAgent</c>, ScenePresence.cs 1435-1485) and the flag is read
    /// back; if the seat still came out a child, this clears it and asks the
    /// graph for its own recount the way <c>Sets/RegionIdentity.cs</c> 209-226
    /// does, so the recording's <c>child false</c> is a read and not a hope.
    /// </summary>
    private static TestClient RsoRootViewer(SchedulerHarness h, RsoSeat seat)
    {
        TestClient client = Viewer(h, seat.Id, seat.At);
        ScenePresence presence = h.Scene.GetScenePresence(seat.Id);
        if (presence == null)
            throw new InvalidOperationException("the harness did not seat " + seat.Name);
        if (presence.IsChildAgent)
        {
            presence.IsChildAgent = false;
            h.Scene.SceneGraph.RecalculateStats();
        }
        return client;
    }

    /// <summary>
    /// A viewer the scene holds as a child agent, seated the pin's own child way:
    /// <c>SceneHelpers.AddChildScenePresence</c> marks the agent's data as a
    /// child and runs <c>IntroduceClientToScene</c> alone, stopping before the
    /// <c>CompleteMovement</c> call <c>AddScenePresence</c> makes, so the flag
    /// the <c>ScenePresence</c> constructor set (1185) stays set.
    /// </summary>
    private static TestClient RsoChildViewer(SchedulerHarness h, RsoSeat seat)
    {
        ScenePresence presence = SceneHelpers.AddChildScenePresence(h.Scene, seat.Id);
        presence.AbsolutePosition = seat.At;
        if (Vector3.Distance(presence.AbsolutePosition, seat.At) > 0.01f)
            throw new InvalidOperationException(
                "child " + seat.Id + " is at " + presence.AbsolutePosition + ", not " + seat.At);
        return (TestClient)presence.ControllingClient;
    }

    /// <summary>
    /// One listener prim the run holds: what the file declares, the channel its
    /// script's one llListen holds, and the tap that sees its events. The
    /// channel is declared in the row because a section's evidence is which of
    /// the run's listeners heard it, and a listener the row does not name a
    /// channel for cannot be told apart from one on another channel.
    /// </summary>
    internal sealed record RsoListenerRecord(
        string Name, UUID Id, Vector3 At, UUID Owner, UUID? Worn, int Channel, EventTap Tap);

    /// <summary>
    /// The run's shared state: the chat lines the hook took, the seats and their
    /// calls, every listener prim's tap and every speaker's item. A section takes
    /// a mark of the first three when it opens, so its rows are its own and not
    /// the whole run's.
    /// </summary>
    internal sealed class RsoWorld
    {
        private readonly SchedulerHarness m_h;
        private readonly List<RsoListenerRecord> m_listeners = new();
        private readonly List<UUID> m_speakers = new();

        public readonly List<RsoLine> Lines = new();
        private readonly List<RsoRig> Seats = new();
        private readonly List<(string Name, string Text)> m_scripts;

        public RsoWorld(SchedulerHarness h, List<(string Name, string Text)> scripts)
        {
            m_h = h;
            m_scripts = scripts;
        }

        /// <summary>
        /// Keep the text the pin is about to compile for one section, under the
        /// file name the set lists it as. Called before the rez, so the input
        /// the set writes is the source the engine ran even where the run stops.
        /// </summary>
        public void Script(string section, string text)
            => m_scripts.Add(("region-say-owner-say-" + section + ".lsl", text));

        /// <summary>
        /// Seat every seat of the run, once, and write the file's <c>seat</c> rows
        /// in the order they were seated. The flag each row carries is the
        /// presence's own <c>IsChildAgent</c> read back after the seat is made.
        /// </summary>
        public void Seat(StringBuilder sb)
        {
            foreach (RsoSeat seat in RsoAllSeats)
            {
                RsoRig rig = RsoRig.Of(m_h, seat);
                Seats.Add(rig);
                Line(sb, "seat " + rig.Seat.Name + " " + rig.Seat.Id + " at " + V(rig.Seat.At)
                     + " child " + (rig.Child ? "true" : "false"));
            }
        }

        public IEnumerable<string> Names() => m_listeners.Select(l => l.Name);

        public IEnumerable<UUID> Speakers() => m_speakers;

        public EventTap Tap(string name) => Find(name).Tap;

        private RsoListenerRecord Find(string name)
            => m_listeners.FirstOrDefault(l => l.Name == name)
               ?? throw new InvalidOperationException("no listener is named " + name);

        /// <summary>Rez a listener prim, put one llListen in it and wait for the registration.</summary>
        public void Listener(string name, UUID id, Vector3 at, UUID owner, UUID? worn, int channel)
        {
            SceneObjectPart part = AddPrim(m_h, name, id, at);
            part.OwnerID = owner;
            if (worn != null)
            {
                part.ParentGroup.IsAttachment = true;
                part.ParentGroup.AttachedAvatar = worn.Value;
            }
            UUID item = m_h.RezScriptInto(part, RsoListenScript(channel));
            var tap = new EventTap(m_h, item);
            if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.STATE_ENTRY)
                               && m_h.RunStateOf(item) == "Waiting", Cap))
                throw new InvalidOperationException(name + " did not register its listen: " + m_h.Diagnose(item));
            m_listeners.Add(new RsoListenerRecord(name, id, at, owner, worn, channel, tap));
        }

        /// <summary>Open one section: write its two opening rows and mark every list its rows read from.</summary>
        public RsoStage Begin(StringBuilder sb, string section, string primName, UUID primId, Vector3 at, UUID owner)
        {
            Line(sb, "section " + section);
            Line(sb, "speaker " + primName + " " + primId + " at " + V(at) + " owner " + owner);
            return new RsoStage(this, sb, section, primName, primId, at, owner);
        }

        /// <summary>
        /// One section that delivered nothing at all: a speaker, a fixed window,
        /// the checks that make the absence evidence rather than a gap, and the
        /// <c>quiet</c> row that says so in the file.
        /// </summary>
        public void Quiet(StringBuilder sb, string section, string primName, UUID primId, Vector3 at, UUID owner,
                          string call)
        {
            RsoStage stage = Begin(sb, section, primName, primId, at, owner);
            stage.Speak(call);
            stage.RequireNoLines();
            Require(stage.ViewerDelta() == 0, "the " + section + " section reached " + stage.ViewerDelta() + " viewers");
            foreach (string name in Names())
                Require(stage.SettleHeard(name) == 0,
                    "the " + section + " section posted a listen event, and its refusal delivers nothing");
            Line(sb, "quiet " + section);
            stage.End();
        }

        int LineCount()
        {
            lock (Lines) return Lines.Count;
        }

        RsoLine[] LinesFrom(int mark, UUID speaker)
        {
            lock (Lines) return Lines.Skip(mark).Where(l => l.Sender == speaker).ToArray();
        }

        int[] CallMark()
        {
            var mark = new int[Seats.Count];
            for (int i = 0; i < Seats.Count; i++)
            {
                lock (Seats[i].Calls) mark[i] = Seats[i].Calls.Count;
            }
            return mark;
        }

        ChatCall[] CallsFrom(int index, int mark)
        {
            lock (Seats[index].Calls) return Seats[index].Calls.Skip(mark).ToArray();
        }

        int SeatsSeen()
        {
            int total = 0;
            foreach (RsoRig rig in Seats)
            {
                lock (rig.Calls) total += rig.Calls.Count;
            }
            return total;
        }

        int[] TapMark() => m_listeners.Select(l => CountHeard(l.Tap)).ToArray();

        int TapHeard(string name) => CountHeard(Find(name).Tap);

        int TapIndex(string name)
        {
            for (int i = 0; i < m_listeners.Count; i++)
            {
                if (m_listeners[i].Name == name) return i;
            }
            throw new InvalidOperationException("no listener is named " + name);
        }

        static int CountHeard(EventTap tap)
            => tap.Seen().Count(e => e.EventType == SupportedEventList.Events.LISTEN);

        void Speaker(UUID item) => m_speakers.Add(item);

        /// <summary>
        /// One section: its opening rows are already written, its marks are
        /// taken, and everything below reads the run's state since them.
        /// </summary>
        internal sealed class RsoStage
        {
            private readonly RsoWorld m_w;
            private readonly StringBuilder m_sb;
            private readonly string m_section;
            private readonly string m_primName;
            private readonly UUID m_speaker;
            private readonly Vector3 m_at;
            private readonly UUID m_owner;
            private readonly int m_lineMark;
            private readonly int[] m_callMark;
            private readonly int[] m_tapMark;
            private readonly HashSet<string> m_declared = new();
            private UUID m_item;

            public RsoStage(
                RsoWorld world, StringBuilder sb, string section, string primName, UUID speaker, Vector3 at, UUID owner)
            {
                m_w = world;
                m_sb = sb;
                m_section = section;
                m_primName = primName;
                m_speaker = speaker;
                m_at = at;
                m_owner = owner;
                m_lineMark = world.LineCount();
                m_callMark = world.CallMark();
                m_tapMark = world.TapMark();
            }

            /// <summary>
            /// Rez the section's speaker with <paramref name="call"/> as the one
            /// call its <c>state_entry</c> makes, drive it to Waiting and keep
            /// its item.
            /// </summary>
            public void Speak(string call) => SpeakScript(RsoLsl(call));

            /// <summary>The same over a script the set wrote whole, which the cut section's is.</summary>
            public void SpeakScript(string script)
            {
                m_w.Script(m_section, script);
                SceneObjectPart part = AddPrim(m_w.m_h, m_primName, m_speaker, m_at);
                part.OwnerID = m_owner;
                m_item = m_w.m_h.RezScriptInto(part, script);
                if (!RsoWaiting(m_w.m_h, m_item))
                    throw new InvalidOperationException(
                        m_primName + " did not finish state_entry: " + m_w.m_h.Diagnose(m_item));
                m_w.Speaker(m_item);
            }

            /// <summary>Declare a listener the section first rezzes, from what the run recorded of it.</summary>
            public void DeclareListener(string name)
            {
                if (!m_declared.Add(name))
                    throw new InvalidOperationException(name + " is declared twice in " + m_section);
                RsoListenerRecord listener = m_w.Find(name);
                Line(m_sb, "listener " + listener.Name + " " + listener.Id + " at " + V(listener.At)
                     + " owner " + listener.Owner + " worn " + (listener.Worn?.ToString() ?? "-")
                     + " channel " + listener.Channel);
            }

            /// <summary>The section's chat lines, checked against how many the pin raised.</summary>
            public void AppendLines(int expected)
            {
                RsoLine[] section = m_w.LinesFrom(m_lineMark, m_speaker);
                Require(section.Length == expected,
                    "the " + m_section + " section raised " + section.Length + " chat lines from "
                    + m_speaker + ", not " + expected);
                foreach (RsoLine line in section)
                {
                    Line(m_sb, "line " + line.Kind + " " + line.Channel
                         + " at " + V(line.At)
                         + " name " + Hex(Encoding.UTF8.GetBytes(line.From))
                         + " from " + line.Sender
                         + " owner " + line.Owner
                         + " message " + Hex(Encoding.UTF8.GetBytes(line.Message)));
                }
            }

            /// <summary>
            /// A section that raised no chat line: every line the scene recorded
            /// in it belongs to somebody else, so the call delivered nothing
            /// through Scene.SimChat — which is llRegionSayTo's and llOwnerSay's
            /// shape, neither of which calls HostSimChat.
            /// </summary>
            public void RequireNoLines()
            {
                RsoLine[] own = m_w.LinesFrom(m_lineMark, m_speaker);
                Require(own.Length == 0,
                    "the " + m_section + " section raised " + own.Length
                    + " chat lines, and the pin never calls Scene.SimChat for this call");
            }

            public RsoLine[] LinesFrom(UUID speaker) => m_w.LinesFrom(m_lineMark, speaker);

            /// <summary>Every seat's calls since the mark, in seat order.</summary>
            public void AppendViewers()
            {
                for (int i = 0; i < m_w.Seats.Count; i++)
                {
                    foreach (ChatCall call in m_w.CallsFrom(i, m_callMark[i]))
                        Line(m_sb, "viewer " + m_w.Seats[i].Seat.Name + " " + call.Fields());
                }
            }

            /// <summary>Every call's datagram, so the row's compare holds each seat's whole delivery.</summary>
            public void AppendPackets()
            {
                for (int i = 0; i < m_w.Seats.Count; i++)
                {
                    foreach (ChatCall call in m_w.CallsFrom(i, m_callMark[i]))
                        Line(m_sb, "packet " + m_w.Seats[i].Seat.Name + " " + Hex(call.Datagram()));
                }
            }

            public void AppendHeard(string name)
            {
                int from = m_tapMark[m_w.TapIndex(name)];
                foreach (PostedEvent evt in m_w.Tap(name).Seen()
                             .Where(e => e.EventType == SupportedEventList.Events.LISTEN).Skip(from))
                {
                    object[] args = evt.Args;
                    if (args.Length != 4 || args[0] is not int channel || args[1] is not string speakerName
                        || args[2] is not string speakerKey || args[3] is not string text)
                        throw new InvalidOperationException(
                            "the listen event does not carry channel, name, key and message");
                    Line(m_sb, "heard " + name + " " + channel
                         + " " + Hex(Encoding.UTF8.GetBytes(speakerName))
                         + " " + Hex(Encoding.UTF8.GetBytes(speakerKey))
                         + " " + Hex(Encoding.UTF8.GetBytes(text)));
                }
            }

            /// <summary>How many listen events this listener has taken since the section opened.</summary>
            public int HeardDelta(string name) => m_w.TapHeard(name) - m_tapMark[m_w.TapIndex(name)];

            /// <summary>
            /// Pump until the listener has taken <paramref name="expected"/> more
            /// than the section opened with, then a fixed window as
            /// whisper-say-shout.txt's uses: a listen the filters refuse must
            /// stay refused, and "no event yet" is not evidence.
            /// </summary>
            public bool PumpHeard(string name, int expected)
            {
                EventTap tap = m_w.Tap(name);
                int target = m_tapMark[m_w.TapIndex(name)] + expected;
                if (!tap.PumpUntil(() => m_w.TapHeard(name) >= target, Cap)) return false;
                tap.PumpFor(TimeSpan.FromMilliseconds(250));
                return m_w.TapHeard(name) == target;
            }

            /// <summary>A fixed window and the count after it: what a listener took, and what stayed taken.</summary>
            public int SettleHeard(string name)
            {
                m_w.Tap(name).PumpFor(TimeSpan.FromMilliseconds(250));
                return HeardDelta(name);
            }

            /// <summary>How many SendChatMessage calls every seat has taken since the section opened.</summary>
            public int ViewerDelta() => m_w.SeatsSeen() - m_callMark.Sum();

            /// <summary>The section's speaker is settled: its script ran to Waiting and left no event behind.</summary>
            public void End()
            {
                if (m_item == default)
                    throw new InvalidOperationException("the " + m_section + " section rezzed no speaker");
                Require(RsoWaiting(m_w.m_h, m_item), m_primName + " is " + m_w.m_h.RunStateOf(m_item));
            }
        }
    }

    // ── The recorded scripts and the pin's cut ───────────────────────────────

    private static string RsoListenScript(int channel)
        => "default\n{\n"
           + "    state_entry()\n    {\n"
           + "        llListen(" + channel + ", \"\", NULL_KEY, \"\");\n    }\n"
           + "    listen(integer channel, string name, key id, string message)\n    {\n    }\n"
           + "}\n";

    /// <summary>One speaker's script: this section's calls and nothing else.</summary>
    private static string RsoLsl(string body)
        => "// P4.F3.2's speaker: this section's calls, nothing else.\n"
           + "default\n{\n"
           + "    state_entry()\n    {\n"
           + "        " + body.Replace("\n", "\n        ").TrimEnd() + "\n"
           + "    }\n"
           + "}\n";

    /// <summary>
    /// The cut section's script: one <c>llRegionSay</c> per case on the channel
    /// no viewer answers and the section's one listener holds, the literals the
    /// run compares against the digests below. The lone half is sliced out of the
    /// pair with the pin's own range rule, as whisper-say-shout.txt's lone section
    /// slices it.
    /// </summary>
    private static string RsoCutScript()
    {
        var sb = new StringBuilder();
        sb.Append("// P4.F3.2's cut speaker: one llRegionSay per case, in list order.\n");
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach ((string Label, string Text, string? Expr) in RsoCutCases)
        {
            sb.Append("        llRegionSay(").Append(RsoCutChannel).Append(", ")
              .Append(Expr ?? RsoLslText(Text)).Append(");\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    /// <summary>
    /// One LSL string literal for `text`. A supplementary character is written
    /// raw, the way whisper-say-shout-cut.lsl writes its emoji and the pinned
    /// compiler reads it; a quote, a backslash and a line feed take LSL's own
    /// escapes.
    /// </summary>
    private static string RsoLslText(string text)
    {
        var sb = new StringBuilder("\"");
        foreach (char c in text)
        {
            switch (c)
            {
                case '"': sb.Append("\\\""); break;
                case '\\': sb.Append("\\\\"); break;
                case '\n': sb.Append("\\n"); break;
                default: sb.Append(c); break;
            }
        }
        return sb.Append('"').ToString();
    }

    /// <summary>The owner the part behind a chat line carries, or the zero uuid.</summary>
    private static UUID RsoSenderOwner(object senderObject)
        => senderObject is SceneObjectPart part ? part.OwnerID : UUID.Zero;

    /// <summary>The pin's own name for a chat type, as the file's <c>line</c> carries it.</summary>
    private static string RsoKind(ChatTypeEnum type) => type switch
    {
        ChatTypeEnum.Whisper => "whisper",
        ChatTypeEnum.Say => "say",
        ChatTypeEnum.Shout => "shout",
        ChatTypeEnum.DebugChannel => "debug",
        ChatTypeEnum.Region => "region",
        ChatTypeEnum.Owner => "owner",
        ChatTypeEnum.Direct => "direct",
        _ => throw new InvalidOperationException("the scene raised a chat of type " + type),
    };

    /// <summary>
    /// The pin's <c>CapCharacters</c> (LSLSystemAPI.cs 1585-1591): 1024 UTF-16
    /// code units, and a surrogate pair the cut would split dropped whole. The
    /// run checks what the engine's own call left against it, so the digests the
    /// file carries are the pin's and not this tool's arithmetic alone.
    /// </summary>
    private static string RsoExpectedCut(string text)
    {
        text ??= string.Empty;
        if (text.Length <= RsoCapCharacters) return text;
        int cut = RsoCapCharacters;
        if (char.IsHighSurrogate(text[cut - 1])) cut--;
        return text.Substring(0, cut);
    }

    private static string RsoSha(string text)
        => Hex(SHA256.HashData(Encoding.UTF8.GetBytes(text)));

    private static bool RsoWaiting(SchedulerHarness h, UUID item)
        => h.PumpUntil(() => h.RunStateOf(item) == "Waiting", Cap);
}
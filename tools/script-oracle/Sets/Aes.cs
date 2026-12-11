// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// ossl-aes.txt: the four `osAES` functions (P4.F1.15, Q353), eight sections,
// each one run on the pin's engine. "empty": every guard answers the empty
// string with no shout. "exact": `osAESEncryptTo` under a fixed IV string is
// deterministic, so the two texts are the pin's own and `osAESDecryptFrom`
// returns the plaintext. "encrypt": `osAESEncrypt` draws a fresh random IV,
// so the text is not bit-exact; the section records the shape the pin writes
// (32 uppercase-hex IV units, a colon, lowercase-hex ciphertext), that two
// runs differ, and that a decrypt returns the plaintext. "shout": a decrypt
// whose text does not parse answers the empty string with the `ShoutError`
// shout on DEBUG_CHANNEL and the script goes on. "wrongkey": a well-formed
// payload under the wrong secret throws out of the uncapped decryptor and
// `TerminateWithError` stops the script with the padding message, on a fixed
// asset so the shout reproduces. "shortiv" and "partialblock": the other two
// throws the uncapped decrypt path leaves, an IV part that is not a block and
// a ciphertext part that is not a whole number of them, each recorded from the
// pin's own `terminated=` text so the kill shout is the engine's and not a
// port's. "switchoff": the four are ungated, so with
// [OSSL] AllowOSFunctions = false they still answer. The eight .lsl sources are
// the Inputs; ossl-aes.sha256 is the SHA-256 of ossl-aes.txt alone (Q432).
// The Rust compare in crates/ferroan-scripting/tests/ossl_aes.rs replays the
// eight on the patched engine.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class AesSet : RecordingSet
    {
        public override string Name => "ossl-aes";

        public override string Record(string revision, bool yengine) => RunAes(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("aes-empty.lsl", EmptyScript),
                ("aes-exact.lsl", ExactIvScript),
                ("aes-encrypt.lsl", EncryptScript),
                ("aes-shout.lsl", AesShoutScript),
                ("aes-wrongkey.lsl", WrongKeyScript),
                ("aes-shortiv.lsl", ShortIvScript),
                ("aes-partialblock.lsl", PartialBlockScript),
                ("aes-switchoff.lsl", SwitchOffScript),
            };
    }

    // The assets the three kill sections rez with (Q353), for the same reason
    // as KillAsset: TerminateWithError's shout carries the script's asset key
    // (PhloxExecutionScheduler.cs 3475), so a fixed key reproduces. Each kill
    // section needs its OWN asset: the oracle runs every section in one process
    // and RezScript keys on the asset, so two sections sharing one key hand back
    // the first section's script. Shortiv once ran wrongkey's payload that way
    // and came back with the padding message instead of its own IV-length throw,
    // which is how the recording caught it.
    private static readonly UUID AesKillAsset = new("00000000-0000-0000-0000-000000035301");
    private static readonly UUID AesShortIvAsset = new("00000000-0000-0000-0000-000000035302");
    private static readonly UUID AesPartialBlockAsset = new("00000000-0000-0000-0000-000000035304");

    // Every guard answers the empty string before any work, with no shout:
    // an empty secret or plaintext from all four, and the two `_From`/`_To`
    // forms also for an empty IV string (LSLSystemAPI.cs 11885-11916).
    private const string EmptyScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"e[\" + osAESEncrypt(\"\", \"x\") + \"]\");\n"
        + "        llSay(0, \"d[\" + osAESDecrypt(\"s\", \"\") + \"]\");\n"
        + "        llSay(0, \"et[\" + osAESEncryptTo(\"s\", \"x\", \"\") + \"]\");\n"
        + "        llSay(0, \"df[\" + osAESDecryptFrom(\"s\", \"00000000000000000000000000000000:00\", \"\") + \"]\");\n"
        + "    }\n}\n";

    // `osAESEncryptTo` under a fixed IV string is deterministic — the IV is
    // MD5 of the IV string's bytes — so both texts are the pin's own and the
    // decrypts return the plaintexts. Two pairs, so the derivation is shown
    // to depend on the secret and the IV string and not be a constant.
    private const string ExactIvScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        string t = osAESEncryptTo(\"secret\", \"Hello, AES!\", \"lane-l-fixed-iv\");\n"
        + "        llSay(0, t);\n"
        + "        llSay(0, \"back \" + osAESDecryptFrom(\"secret\", t, \"lane-l-fixed-iv\"));\n"
        + "        string u = osAESEncryptTo(\"other\", \"Second case, different bytes.\", \"iv-two\");\n"
        + "        llSay(0, u);\n"
        + "        llSay(0, \"back2 \" + osAESDecryptFrom(\"other\", u, \"iv-two\"));\n"
        + "    }\n}\n";

    // `osAESEncrypt` draws a fresh random IV (MD5 of a random UUID's bytes),
    // so the text differs run to run. The section records only what is
    // deterministic about it: the shape (the colon at 32, the IV part 32 hex
    // units, the ciphertext part 32 hex units for a ten-byte plaintext padded
    // to one block), that two runs differ, and that a decrypt returns the
    // plaintext. The case is read at run time so no fold can answer it.
    private const string EncryptScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        string a = osAESEncrypt(\"lane-lane\", \"shape case\");\n"
        + "        string b = osAESEncrypt(\"lane-lane\", \"shape case\");\n"
        + "        string back = osAESDecrypt(\"lane-lane\", a);\n"
        + "        integer c = llSubStringIndex(a, \":\");\n"
        + "        string iv = llGetSubString(a, 0, c - 1);\n"
        + "        string ct = llGetSubString(a, c + 1, -1);\n"
        + "        llSay(0, \"len \" + (string)llStringLength(a));\n"
        + "        llSay(0, \"colon \" + (string)c);\n"
        + "        llSay(0, \"ivlen \" + (string)llStringLength(iv));\n"
        + "        llSay(0, \"ctlen \" + (string)llStringLength(ct));\n"
        + "        llSay(0, \"distinct \" + (string)(a != b));\n"
        + "        llSay(0, \"roundtrip \" + (string)(back == \"shape case\"));\n"
        + "    }\n}\n";

    // A decrypt whose text does not parse — no colon, a non-hex character, an
    // empty ciphertext part — answers the empty string (Util.cs 1447-1463),
    // so the API shouts its `ShoutError` text and the script goes on. The IV
    // part is 16 bytes in each so the IV setter never throws; only the
    // empty-result shout fires. Named `AesShoutScript`, not `ShoutScript`:
    // every set is one `partial class Program`, and Q363's `ListMatch.cs`
    // holds a `ShoutScript()` method there, so the bare name is CS0102.
    private const string AesShoutScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        string a = osAESDecrypt(\"s\", \"nocolon\");\n"
        + "        llSay(0, \"a[\" + a + \"]\");\n"
        + "        string b = osAESDecrypt(\"s\", \"00000000000000000000000000000000:000g0000\");\n"
        + "        llSay(0, \"b[\" + b + \"]\");\n"
        + "        string c = osAESDecrypt(\"s\", \"00000000000000000000000000000000:\");\n"
        + "        llSay(0, \"c[\" + c + \"]\");\n"
        + "    }\n}\n";

    // A well-formed payload encrypted under "right-secret" with a fixed IV,
    // decrypted under "wrong1": the garbage the wrong key answers has invalid
    // PKCS7 padding, the decryptor has no catch (Util.cs 1474-1479), and the
    // script dies with the pin's TerminateWithError stop. "after" is never
    // said. The payload is produced at run time by the pin's own encrypt, so
    // it is the engine's bytes and not a literal.
    private const string WrongKeyScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        string good = osAESEncryptTo(\"right-secret\", \"Hello, AES!\", \"lane-l-fixed-iv\");\n"
        + "        string bad = osAESDecryptFrom(\"wrong1\", good, \"lane-l-fixed-iv\");\n"
        + "        llSay(0, \"after \" + bad);\n"
        + "    }\n}\n";

    // The IV part is one byte, not a block. `aes.IV = iv` (Util.cs 1469) sits
    // outside the hex try, so the runtime's IV-length message throws there and
    // `TerminateWithError` stops the script before any decryption. "after" is
    // never said. The pin's own `terminated=` text is the recording's evidence
    // for the message the port carries, not the port's.
    private const string ShortIvScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        string t = osAESDecrypt(\"s\", \"00:0000000000000000\");\n"
        + "        llSay(0, \"after \" + t);\n"
        + "    }\n}\n";

    // The ciphertext part is 8 bytes, not a whole number of 16-byte blocks, so
    // the uncapped decryptor's ReadToEnd throws the incomplete-block message
    // (Util.cs 1474-1479). The IV part is a full 16 bytes so the IV setter does
    // not throw first. "after" is never said. As with shortiv, the pin's own
    // `terminated=` text is the recording's evidence for the message.
    private const string PartialBlockScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        string t = osAESDecrypt(\"s\", \"00000000000000000000000000000000:0000000000000000\");\n"
        + "        llSay(0, \"after \" + t);\n"
        + "    }\n}\n";

    // The four are ungated upstream (LSLSystemAPI.cs 11883-11916 carry no
    // OsslCheck), so with the master switch off they still answer.
    private const string SwitchOffScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        string t = osAESEncryptTo(\"secret\", \"Hello, AES!\", \"lane-l-fixed-iv\");\n"
        + "        llSay(0, t);\n"
        + "    }\n}\n";

    private static string RunAes(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);

        // ── empty: every guard answers "" with no shout ──
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            Line(sb, "engine " + h.Engine.Name);
            UUID item = h.RezScript(EmptyScript);
            AppendContinuing(sb, h, item, EmptyScript, "empty", 4);
        }

        // ── exact: the fixed-IV texts and their decrypts ──
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(ExactIvScript);
            AppendContinuing(sb, h, item, ExactIvScript, "exact", 4);
        }

        // ── encrypt: the random-IV shape, distinctness and roundtrip ──
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(EncryptScript);
            AppendContinuing(sb, h, item, EncryptScript, "encrypt", 6);
        }

        // ── shout: the empty-result decrypts shout and the script goes on ──
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(AesShoutScript);
            AppendContinuing(sb, h, item, AesShoutScript, "shout", 7);
        }

        // ── wrongkey: the uncapped decryptor kills the script ──
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(WrongKeyScript, AesKillAsset);
            AppendKill(sb, h, item, WrongKeyScript, "wrongkey", AesKillAsset,
                "Padding is invalid and cannot be removed.");
        }

        // ── shortiv: the IV part is not a block, the aes.IV setter throws ──
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(ShortIvScript, AesShortIvAsset);
            AppendKill(sb, h, item, ShortIvScript, "shortiv", AesShortIvAsset,
                "Specified initialization vector (IV) does not match the block size for this algorithm.");
        }

        // ── partialblock: the ciphertext is not a whole number of blocks ──
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(PartialBlockScript, AesPartialBlockAsset);
            AppendKill(sb, h, item, PartialBlockScript, "partialblock", AesPartialBlockAsset,
                "The input data is not a complete block.");
        }

        // ── switchoff: ungated, the four answer with the master switch off ──
        using (var h = new SchedulerHarness(cfg => cfg.AddConfig("OSSL").Set("AllowOSFunctions", "false"),
                   withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(SwitchOffScript);
            AppendContinuing(sb, h, item, SwitchOffScript, "switchoff", 1);
        }

        return sb.ToString();
    }

    /// <summary>
    /// One section whose script finishes on its own: rez <paramref name="source"/>,
    /// pump until it has said <paramref name="expected"/> lines and waits, and
    /// record every say and the run state.
    /// </summary>
    private static void AppendContinuing(
        StringBuilder sb,
        SchedulerHarness h,
        UUID item,
        string source,
        string section,
        int expected)
    {
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => h.SaidOn.Count >= expected && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException($"the {section} script did not finish: " + h.Diagnose(item));
        // A fixed window after it, so a line that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException($"the {section} script is " + h.RunStateOf(item));
        if (h.SaidOn.Count != expected)
            throw new InvalidOperationException($"the {section} script said {h.SaidOn.Count} lines, not {expected}");
        Line(sb, "section " + section);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        foreach (var (channel, message) in h.SaidOn)
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "run-state " + h.RunStateOf(item));
    }

    /// <summary>
    /// A kill section: the script is stopped by the uncapped decrypt path, and
    /// the recording holds the say it made before, the TerminateWithError shout
    /// on DEBUG_CHANNEL carrying the fixed asset and <paramref name="terminated"/>,
    /// the dead script's status and that it is off the run queue. "after" was
    /// never said. <paramref name="terminated"/> is the message the pin's own
    /// engine leaves, asserted here so a recording only lands when the engine
    /// threw it, not when the port guessed it.
    /// </summary>
    private static void AppendKill(
        StringBuilder sb,
        SchedulerHarness h,
        UUID item,
        string source,
        string section,
        UUID asset,
        string terminated)
    {
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => h.RunStateOf(item) == "Killed", Cap))
            throw new InvalidOperationException($"the {section} script was not killed: " + h.Diagnose(item));
        tap.PumpFor(TimeSpan.FromMilliseconds(500));

        string status = h.StatusOf(item);
        if (!status.Contains("RunState=Killed") || !status.Contains("GeneralEnable=False") ||
            !status.Contains("terminated=" + terminated))
            throw new InvalidOperationException($"the {section} script's status is " + status);
        bool onRunQueue = h.IsOnRunQueue(item);
        if (onRunQueue)
            throw new InvalidOperationException($"the {section} script is still on the run queue");

        if (h.SaidOn.Count != 2)
            throw new InvalidOperationException($"the {section} run said {h.SaidOn.Count} lines, not two");
        var (firstChannel, firstMessage) = h.SaidOn[0];
        if (firstChannel != 0 || firstMessage != "before")
            throw new InvalidOperationException($"the first say is {firstChannel} {firstMessage}");
        var (shoutChannel, shoutMessage) = h.SaidOn[1];
        if (shoutChannel != global::Phlox.ScriptEngine.SlConst.DEBUG_CHANNEL)
            throw new InvalidOperationException("the kill shout is on channel " + shoutChannel);
        string expected =
            "Script error: Script " + asset +
            " encountered a problem and was stopped: " + terminated;
        if (shoutMessage != expected)
            throw new InvalidOperationException("the kill shout is " + shoutMessage);

        Line(sb, "section " + section);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        Line(sb, "asset " + asset);
        foreach (var (channel, message) in h.SaidOn)
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "status " + status);
        Line(sb, "on-run-queue " + (onRunQueue ? "true" : "false"));
        Line(sb, "queue " + tap.Queue().Count);
    }
}
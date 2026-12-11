// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// json-lone-surrogate-get.txt: P4.F2.6 (Q360). The script says one marker line,
// then calls llJsonGetValue on a JSON string holding a lone \ud800 escape.
// Phlox's GetString() is not caught (LSLSystemAPI.cs 17777, 18238), so the
// script stops; the recording shows that it ran and died in the JSON call: the
// marker say, the stopped state, the terminated reason and the shout
// TerminateWithError makes (the shared run is RunJsonDies in Program.cs). The
// Rust compare in crates/ferroan-scripting/src/json.rs asserts the Rust call
// throws the same text.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class JsonLoneSurrogateGetSet : RecordingSet
    {
        public override string Name => "json-lone-surrogate-get";

        public override string Record(string revision, bool yengine) =>
            RunJsonDies(revision, yengine, SurrogateGetScript, SurrogateGetAsset, SurrogateGetItem);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("json-lone-surrogate-get.lsl", SurrogateGetScript) };
    }

    private static readonly string SurrogateGetScript = """
        // P4.F2.6 (Q360): llJsonGetValue of a lone \ud800 escape stops the script.
        default
        {
            state_entry()
            {
                llSay(0, "before");
                string v = llJsonGetValue("\"\\ud800\"", []);
            }
        }
        """;

    // The death runs rez with both ids pinned, so the shout's asset id is fixed.
    private static readonly UUID SurrogateGetAsset = new("00000000-0000-0000-0000-000000005151");
    private static readonly UUID SurrogateGetItem = new("00000000-0000-0000-0000-000000005152");
}

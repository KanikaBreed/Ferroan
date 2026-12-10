// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// json-lone-surrogate-list.txt: P4.F2.6 (Q360). The script says one marker line,
// then calls llJson2List on a JSON string holding a lone \ud800 escape.
// Phlox's GetString() is not caught (LSLSystemAPI.cs 17777, 18238), so the
// script stops; the recording shows that it ran and died in the JSON call: the
// marker say, the stopped state, the terminated reason and the shout
// TerminateWithError makes (the shared run is RunJsonDies in Program.cs). The
// Rust compare in crates/ferroan-scripting/src/json.rs asserts the Rust call
// throws the same text.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class JsonLoneSurrogateListSet : RecordingSet
    {
        public override string Name => "json-lone-surrogate-list";

        public override string Record(string revision, bool yengine) =>
            RunJsonDies(revision, yengine, SurrogateListScript, SurrogateListAsset, SurrogateListItem);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("json-lone-surrogate-list.lsl", SurrogateListScript) };
    }

    private static readonly string SurrogateListScript = """
        // P4.F2.6 (Q360): llJson2List of a lone \ud800 escape stops the script.
        default
        {
            state_entry()
            {
                llSay(0, "before");
                list v = llJson2List("[\"\\ud800\"]");
            }
        }
        """;

    private static readonly UUID SurrogateListAsset = new("00000000-0000-0000-0000-000000005251");
    private static readonly UUID SurrogateListItem = new("00000000-0000-0000-0000-000000005252");
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later
//
// The one block Ferroan's template adds to libopenmetaverse follows
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs (SendInstantMessage)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a (Pin10)
// After BinaryBucket that method writes four bytes, commented there as
// "EstateBlock" holding the estate's EstateID, as a little-endian U32 zero.
// Nothing here comes from the Second Life viewer template or Aurora Viewer
// (rewritten for the MIT relicense, Q409).

using System.Text.Json.Nodes;

namespace Ferroan.ReferenceOracle;

internal static partial class PacketCases
{
    const string TranquillityRevision = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";
    static List<TemplateMessage> extendedTemplate;

    // The header is a placeholder; only the block after it is used.
    const string Suffixes = """
        version 2.0
        { ImprovedInstantMessage Low 0 NotTrusted Unencoded
          { EstateBlock Single { EstateID U32 } } }
        """;

    static string BlockShape(TemplateBlock block) =>
        block.Name + " " + block.Kind + " " + block.Count + " "
        + string.Join(";", block.Fields.Select(field => field.Name + " " + field.Type + " " + field.Size));

    // The committed template must equal libopenmetaverse message for message,
    // header for header and block for block, except for the blocks listed in
    // Suffixes, which must end their message.
    static void ValidateExtensions(List<TemplateMessage> reference, List<TemplateMessage> committed)
    {
        var suffixes = Parse(Suffixes).ToDictionary(message => message.Name, StringComparer.Ordinal);
        if (reference.Count != committed.Count)
            throw new InvalidOperationException("the committed template changed the message count");
        for (int i = 0; i < reference.Count; i++)
        {
            TemplateMessage original = reference[i];
            TemplateMessage actual = committed[i];
            if (original.Header != actual.Header)
                throw new InvalidOperationException("the committed template changed a libopenmetaverse header: " + original.Name);
            var expected = original.Blocks.AsEnumerable();
            if (suffixes.TryGetValue(original.Name, out TemplateMessage extra))
                expected = expected.Concat(extra.Blocks);
            if (!expected.Select(BlockShape).SequenceEqual(actual.Blocks.Select(BlockShape)))
                throw new InvalidOperationException("the committed template has an unapproved block change: " + original.Name);
        }
    }

    // The validator itself: the approved suffix passes, and each single change
    // to a header, an existing field or the suffix is refused.
    static void CheckExtensionValidation()
    {
        const string original = "version 2.0 { ImprovedInstantMessage Low 254 NotTrusted Zerocoded { MessageBlock Single { BinaryBucket Variable 2 } } }";
        const string valid = "version 2.0 { ImprovedInstantMessage Low 254 NotTrusted Zerocoded { MessageBlock Single { BinaryBucket Variable 2 } } { EstateBlock Single { EstateID U32 } } }";
        var reference = Parse(original);
        ValidateExtensions(reference, Parse(valid));
        foreach (string invalid in new[]
        {
            original,
            valid.Replace("Low 254", "Low 255"),
            valid.Replace("NotTrusted", "Trusted"),
            valid.Replace("Zerocoded", "Unencoded"),
            valid.Replace("BinaryBucket Variable 2", "BinaryBucket Variable 1"),
            valid.Replace("EstateID U32", "EstateID S32"),
            valid.Replace("EstateBlock Single", "EstateBlock Variable"),
            valid.Replace("{ EstateBlock Single { EstateID U32 } }", "{ EstateBlock Single { EstateID U32 } } { Extra Variable { Data Variable 2 } }"),
        })
        {
            bool rejected = false;
            try { ValidateExtensions(reference, Parse(invalid)); }
            catch (InvalidOperationException) { rejected = true; }
            if (!rejected)
                throw new InvalidOperationException("extension validator accepted an unapproved template change");
        }
    }

    // One packet-extension case per message in Suffixes: the generic encoder
    // over the committed layout, whose raw bytes must start with the
    // libopenmetaverse encoding of the same message.
    static void AddExtensions(List<Fixture> list)
    {
        List<TemplateMessage> suffixes = Parse(Suffixes);
        foreach (TemplateMessage suffix in suffixes)
        {
            TemplateMessage original = template.Single(message => message.Name == suffix.Name);
            TemplateMessage extended = extendedTemplate.Single(message => message.Name == suffix.Name);
            byte[] prefix = EncodeRaw(original);
            byte[] raw = EncodeRaw(extended);
            if (!raw.AsSpan(0, prefix.Length).SequenceEqual(prefix))
                throw new InvalidOperationException("extended fixture changed libopenmetaverse raw prefix: " + suffix.Name);
            byte[] wire = MaybeZero(raw);
            bool hasClass = TryClass(original) != null;
            var parms = new JsonObject
            {
                ["name"] = suffix.Name,
                ["frequency"] = original.Frequency,
                ["number"] = (int)original.Number,
                ["has_class"] = hasClass,
                ["tranquillity"] = TranquillityRevision,
                ["tranquillity_source"] = "Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs::SendInstantMessage",
                ["libopenmetaverse_comparison"] = "raw-prefix-before-zerocoding",
                ["libopenmetaverse_prefix_bytes"] = prefix.Length,
                ["extension_source"] = "template-generated; the captured C# sender is fixtures/trailing",
                ["appended_blocks"] = new JsonArray(suffix.Blocks.Select(block => JsonValue.Create(block.Name)).ToArray()),
            };
            list.Add(new Fixture
            {
                Id = "packet-extension/" + suffix.Name,
                Family = "packet-extension",
                Format = "datagram",
                File = "packet-extension/" + suffix.Name + ".bin",
                Payload = wire,
                Params = parms,
                Decoded = Codec.Decode("packet-extension", "datagram", wire, parms),
                RoundTrip = Codec.RoundTrips("packet-extension", "datagram", wire, parms),
            });
        }
        Console.WriteLine("packet extensions: " + suffixes.Count + " Tranquillity layout matches the libopenmetaverse raw prefix; original class comparisons retained.");
    }
}

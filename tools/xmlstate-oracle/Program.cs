// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The .NET writer behaviour the YEngine snapshot wrapper ports (Q283, P4.25b).
//
// The wrapper is the document XMRInstance.GetExecutionState (XMRInstCapture.cs
// 57-218) builds with XmlDocument and XMREngine.GetXMLState (XMREngine.cs
// 1132-1170) wraps, and the snapshot blob is the MigrateOutEventHandler stream
// (XMRInstCapture.cs 225-232) whose raw writes are BinaryWriter's. The pin's
// committed capture (fixtures/script-oracle/snapshot.txt, the Q279 recording)
// proves the document byte for byte for the states it rezzed; this probe
// records the parts of the same .NET calls that capture never exercises, so
// the port's escaping, binary writes and composite texts have a committed
// authority beside it:
//
//   shape    the empty-element and attribute serialization of the elements
//            GetExecutionState appends with no children (<Plugins />,
//            <EventQueue />) and with attributes (<Permissions ... />), built
//            with the pin's own calls (doc.CreateElement("", name, ""),
//            CreateAttribute, Attributes.Append, doc.OuterXml).
//   attr     one attribute value through the pin's attribute calls, per test
//            value: what XmlDocument.OuterXml escapes and what it keeps.
//   text     the same value as one text node (CreateTextNode), where the
//            <param>, <plugin> and <Snapshot> texts ride.
//   binary   BinaryWriter.Write's bytes for the raw values MigrateOut writes
//            around the codec's arrays (XMRInstAbstract.cs 1484-1507): the
//            "**newStateCode**" marker string, an int, the empty closing
//            string, a bool and the two length forms of Write(string).
//   vector   the composite texts the values' own ToString writes, transcribed
//            from the pin: Vector3.ToString (LSL_Types.cs 180),
//            Quaternion.ToString (LSL_Types.cs 696) and LSLFloat.ToString
//            (LSL_Types.cs 3180-3183), each String.Format under
//            Culture.FormatProvider (Culture.cs 91, the en-US culture
//            tools/script-oracle's harness sets).
//   typename the spelling GetXMLObject writes as a type attribute (the pin's
//            nested "+" convention), over a stand-in nested pair.
//
// The double and Single default texts are not re-recorded: fixtures/
// format-numbers already commits the standard-format outcomes of .NET 10.0.14
// (Q341's format-oracle), and the wrapper's Double and Single texts are those
// defaults.
//
// Every recorded text is UTF-16 code units as four-digit uppercase hex, the
// encoding a .NET string holds; a build that throws records the exception's
// type name after "throw:". Inputs and results are hex so a control character
// survives the file. The oracle refuses any runtime but the one the pin's
// harness ran on (10.0.15, the runtime docs/found/Q342.md records for
// tools/script-oracle, which tools/culture-oracle pins the same way).
//
// usage: dotnet run --project tools/xmlstate-oracle -- fixtures/xmlstate/escape.txt

using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;
using System.Xml;

if (args.Length != 1)
{
    Console.Error.WriteLine("usage: XmlStateOracle <output.txt>");
    return 2;
}

string description = RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.15", StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description);
    return 1;
}

// The harness's culture setup, as tools/script-oracle's ServerCulture sets it
// (Culture.cs 84 and 99-107): en-US on both thread properties. The escaping
// and the binary writes do not read a culture; the composite texts take the
// provider explicitly, as the pin's lines do.
CultureInfo server = new("en-US", false);
CultureInfo.DefaultThreadCurrentCulture = server;
CultureInfo.CurrentCulture = server;

List<string> lines = new()
{
    "# The .NET writer behaviour the YEngine snapshot wrapper ports (Q283).",
    "# Written by tools/xmlstate-oracle; regenerate with the command in",
    "# README.md beside this file. Every non-comment line is a section line,",
    "# then tab-separated fields; every recorded text is its UTF-16 code units",
    "# as four-digit uppercase hex, and a call that throws records the",
    "# exception type name after \"throw:\". The pin is Tranquillity Pin10",
    "# 7dbaf74dd6d4c520d31875b7e37a31fade29323a (docs/REFERENCES.md).",
    "runtime\t10.0.15",
};

// The test values, as ids and strings. The matrix is the characters the
// wrapper's texts can carry: the five markup characters, the three XML white
// spaces, the control characters a script string can hold, DEL, a C1 control,
// the printable non-ASCII forms the capture's name could hold, U+FFFD (what a
// lossy decode writes), an astral character, and the two literals the capture
// itself carries (a detect name and a vector text).
(string Id, string Value)[] values =
{
    ("empty", ""),
    ("letter", "A"),
    ("space", " "),
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("quot", "\""),
    ("apos", "'"),
    ("tab", "\t"),
    ("lf", "\n"),
    ("cr", "\r"),
    ("nul", "\u0000"),
    ("ctl-01", "\u0001"),
    ("ctl-07", "\u0007"),
    ("ctl-0b", "\u000B"),
    ("ctl-0c", "\u000C"),
    ("ctl-1b", "\u001B"),
    ("del-7f", "\u007F"),
    ("ctl-80", "\u0080"),
    ("nel-85", "\u0085"),
    ("nbsp-a0", "\u00A0"),
    ("e-acute", "\u00E9"),
    ("cjk", "\u4E16"),
    ("ideo-3000", "\u3000"),
    ("feff", "\uFEFF"),
    ("line-sep", "\u2028"),
    ("replacement", "\uFFFD"),
    ("fffe", "\uFFFE"),
    ("ffff", "\uFFFF"),
    ("emoji", "\U0001F600"),
    ("mixed", "a<b>&c\"d'e"),
    ("vector-text", "<0.000000, 0.000000, 0.000000>"),
    ("name-text", "testfirstname testlastname"),
};

lines.Add("section\tshape");
lines.Add(Shape("Plugins"));
lines.Add(Shape("EventQueue"));
lines.Add(ShapeAttrs("Permissions", ("granter", "00000000-0000-0000-0000-000000000000"), ("mask", "0")));
lines.Add(ShapeAttrs("DetectParams", ("key", "00000000-0000-0000-0000-00000000c3c3"), ("linkNum", "0")));
lines.Add(ShapeText("Running", "True"));
lines.Add(ShapeText("Snapshot", "DBAAAAAAAAD/////"));

lines.Add("section\tattr");
foreach ((string id, string value) in values)
{
    lines.Add("attr\t" + id + "\t" + Units(value) + "\t" + AttrOuterXml(value));
}

lines.Add("section\ttext");
foreach ((string id, string value) in values)
{
    lines.Add("text\t" + id + "\t" + Units(value) + "\t" + TextOuterXml(value));
}

lines.Add("section\tbinary");
lines.Add(Binary("marker-string", w => w.Write("**newStateCode**")));
lines.Add(Binary("int-seven", w => w.Write(7)));
lines.Add(Binary("int-minus-one", w => w.Write(-1)));
lines.Add(Binary("empty-string", w => w.Write("")));
lines.Add(Binary("true", w => w.Write(true)));
lines.Add(Binary("false", w => w.Write(false)));
lines.Add(Binary("string-200", w => w.Write(new string('x', 200))));
lines.Add(Binary("string-e-acute", w => w.Write("\u00E9")));
lines.Add(Binary("marker-then-int", w => { w.Write("**newStateCode**"); w.Write(7); }));

lines.Add("section\tvector");
// (id, x, y, z) — the capture's own values first, then the forms the six-decimal
// pattern rounds: a third, a negative zero, a value past one million, the two
// sides of a tie at the seventh decimal, an exact hundred-billion, a subnormal
// and a hundred-trillion with a fraction.
double[][] vectorCases =
{
    new[] { 0.0, 0.0, 0.0 },
    new[] { 12.5, 45.0, 23.0 },
    new[] { 0.3333333333333333, -0.6666666666666666, 0.021197397261857986 },
    new[] { -0.0, 0.0, -0.0 },
    new[] { 1234567.891, 1e20, -1e-7 },
    new[] { 5e-7, 1.5e-7, 0.0000005 },
    new[] { 1e-7, -5e-7, 12345678901234.5 },
    new[] { 1e21, -1e-8, 0.123456789 },
    new[] { double.NaN, double.PositiveInfinity, double.NegativeInfinity },
};
for (int i = 0; i < vectorCases.Length; i++)
{
    double[] c = vectorCases[i];
    string text = string.Format(server, "<{0:0.000000}, {1:0.000000}, {2:0.000000}>", c[0], c[1], c[2]);
    lines.Add("vector\tv" + i + "\t" + Bits(c[0]) + Bits(c[1]) + Bits(c[2]) + "\t" + Units(text));
}
// (id, x, y, z, s) — the capture's rotation first, then the same rounding forms.
double[][] rotationCases =
{
    new[] { 0.0, 0.0, 0.021197397261857986, 0.9997752904891968 },
    new[] { -0.0, 0.0, 0.0, 1.0 },
    new[] { 0.5, 0.5, 0.5, 0.5 },
    new[] { 1e-7, -5e-7, 1234567.891, -1e21 },
};
for (int i = 0; i < rotationCases.Length; i++)
{
    double[] c = rotationCases[i];
    string text = string.Format(server, "<{0:0.000000}, {1:0.000000}, {2:0.000000}, {3:0.000000}>", c[0], c[1], c[2], c[3]);
    lines.Add("rotation\tr" + i + "\t" + Bits(c[0]) + Bits(c[1]) + Bits(c[2]) + Bits(c[3]) + "\t" + Units(text));
}
// LSLFloat.ToString (LSL_Types.cs 3180-3183): the bare six-decimal pattern.
double[] floatCases = { 0.0, 1.5, -2.25, 0.3333333333333333, -0.0, 1234567.891, 5e-7, 1e20, double.NaN, double.PositiveInfinity };
for (int i = 0; i < floatCases.Length; i++)
{
    string text = string.Format(server, "{0:0.000000}", floatCases[i]);
    lines.Add("lslfloat\tf" + i + "\t" + Bits(floatCases[i]) + "\t" + Units(text));
}

// GetXMLObject writes o.GetType().ToString() as the type attribute, and the
// LSL values the wrapper carries are nested inside LSL_Types, so the reader's
// allow-list spells them with the "+" separator. Record the spelling a nested
// type actually answers, over a stand-in nested pair.
lines.Add("section\ttypename");
lines.Add("typename\t" + Units(typeof(Ferroan.XmlStateOracle.ProbeOuter.Nested).ToString()));
lines.Add("typename-fullname\t" + Units(typeof(Ferroan.XmlStateOracle.ProbeOuter.Nested).FullName));

File.WriteAllText(args[0], string.Join("\n", lines) + "\n");
Console.WriteLine("wrote " + args[0] + " (" + lines.Count + " lines)");
return 0;

// The UTF-16 code units of a string, four-digit uppercase hex each.
static string Units(string s)
{
    StringBuilder sb = new(s.Length * 4);
    foreach (char c in s)
    {
        sb.Append(((int)c).ToString("X4"));
    }
    return sb.ToString();
}

// One double's bits, sixteen-digit uppercase hex.
static string Bits(double d)
{
    return BitConverter.DoubleToInt64Bits(d).ToString("X16");
}

// The OuterXml of a document holding one element with the given name and no
// children, built with the pin's calls (doc.CreateElement("", name, "")).
static string Shape(string name)
{
    XmlDocument doc = new();
    XmlElement element = doc.CreateElement("", name, "");
    doc.AppendChild(element);
    return line("shape", name, doc.OuterXml);
}

// The OuterXml of one element with attributes appended in the given order,
// the way GetExecutionState appends <Permissions>'s granter and mask.
static string ShapeAttrs(string name, params (string Key, string Value)[] attrs)
{
    XmlDocument doc = new();
    XmlElement element = doc.CreateElement("", name, "");
    foreach ((string key, string value) in attrs)
    {
        XmlAttribute attribute = doc.CreateAttribute("", key, "");
        attribute.Value = value;
        element.Attributes.Append(attribute);
    }
    doc.AppendChild(element);
    return line("shape", name, doc.OuterXml);
}

// The OuterXml of one element holding one text node, the way GetExecutionState
// appends <Running>'s text.
static string ShapeText(string name, string text)
{
    XmlDocument doc = new();
    XmlElement element = doc.CreateElement("", name, "");
    element.AppendChild(doc.CreateTextNode(text));
    doc.AppendChild(element);
    return line("shape", name, doc.OuterXml);
}

// One attribute value through the pin's attribute calls, recording the OuterXml
// or the exception the write raises.
static string AttrOuterXml(string value)
{
    try
    {
        XmlDocument doc = new();
        XmlElement element = doc.CreateElement("", "e", "");
        XmlAttribute attribute = doc.CreateAttribute("", "attr", "");
        attribute.Value = value;
        element.Attributes.Append(attribute);
        doc.AppendChild(element);
        return Units(doc.OuterXml);
    }
    catch (Exception e)
    {
        return "throw:" + e.GetType().Name;
    }
}

// The same value as one text node.
static string TextOuterXml(string value)
{
    try
    {
        XmlDocument doc = new();
        XmlElement element = doc.CreateElement("", "e", "");
        element.AppendChild(doc.CreateTextNode(value));
        doc.AppendChild(element);
        return Units(doc.OuterXml);
    }
    catch (Exception e)
    {
        return "throw:" + e.GetType().Name;
    }
}

// One BinaryWriter write shape, as lowercase hex bytes.
static string Binary(string id, Action<BinaryWriter> write)
{
    using MemoryStream stream = new();
    using (BinaryWriter writer = new(stream, Encoding.UTF8, leaveOpen: true))
    {
        write(writer);
    }
    return "binary\t" + id + "\t" + Convert.ToHexString(stream.ToArray()).ToLowerInvariant();
}

static string line(string section, string id, string outerXml)
{
    return section + "\t" + id + "\t" + Units(outerXml);
}

// The stand-in nested pair for the typename section: a struct nested in a
// namespaced class, the shape LSL_Types.LSLInteger and its siblings have
// (LSL_Types.cs places them in OpenSim.Region.ScriptEngine.Shared, and the
// reader's allow-list spells nested types with the "+" separator). The
// namespace block keeps the recorded spelling stable across builds; a
// `file`-scoped class would carry a compiler-generated "<Program>hash__"
// prefix that changes with every compile.
namespace Ferroan.XmlStateOracle
{
    internal sealed class ProbeOuter
    {
        internal struct Nested
        {
        }
    }
}

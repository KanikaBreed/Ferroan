// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls the pinned SendArrays and RecvArrays. The C# source is not copied.
// XMRInstAbstract is abstract, so the concrete instance is emitted at runtime
// and allocated without running the script constructor.

using System.Diagnostics;
using System.Reflection;
using System.Reflection.Emit;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using OpenSim.Region.ScriptEngine.Yengine;

if (args.Length != 1 && !(args.Length == 3 && args[0] == "--receive"))
{
    Console.Error.WriteLine("usage: yengine-values-oracle <output-directory>");
    Console.Error.WriteLine("   or: yengine-values-oracle --receive <written-directory> <output-directory>");
    return 2;
}

string description = RuntimeInformation.FrameworkDescription;
if (!description.Contains(Pins.Runtime, StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description + " does not contain " + Pins.Runtime);
    return 1;
}

string reference = FerroanRef();
string repo = Path.Combine(reference, "OpenSim-Tranquillity");
string head = Git(repo, "rev-parse", "HEAD");
if (head != Pins.Pin)
{
    Console.Error.WriteLine("pin is " + head + " not " + Pins.Pin);
    return 1;
}
string dirty = Git(repo, "status", "--porcelain");
if (dirty.Length != 0)
{
    Console.Error.WriteLine("pin checkout is dirty");
    return 1;
}

Lsl.Load();
string[] names =
{
    "arrays", "chars", "floats", "integers", "lists", "objects",
    "rotations", "strings", "vectors", "sdt-objects", "sdt-interfaces",
};
string[] fields =
{
    "iarArrays", "iarChars", "iarFloats", "iarIntegers", "iarLists", "iarObjects",
    "iarRotations", "iarStrings", "iarVectors", "iarSDTClObjs", "iarSDTIntfObjs",
};

if (args.Length == 3 && args[0] == "--receive")
{
    return ReceiveFiles(args[1], args[2], names, fields);
}

var rows = new List<CaseRow>
{
    Capture("shared", false, 0, names, fields, Shared),
    Capture("empty-int-array", false, 0, names, fields, EmptyIntArray),
    Capture("escapes", false, 0, names, fields, Escapes),
    CaptureBytes("bad-utf8", false, 0, names, fields, BadUtf8()),
    Capture("after-empty", false, 1, names, fields, AfterEmpty),
    Capture("self-list", true, 0, names, fields, SelfList),
    Capture("null-in-list", true, 0, names, fields, NullInList),
    Capture("bool-in-objects", true, 0, names, fields, BoolInObjects),
    CaptureBytes("wrong-slot", true, 0, names, fields, WrongSlot()),
    CaptureBytes("lslkey-int", true, 0, names, fields, LslKeyInt()),
    CaptureBytes("unknown-code", true, 0, names, fields, UnknownCode()),
    Capture("equal-strings", false, 0, names, fields, EqualStrings),
    Capture("shared-array", false, 0, names, fields, SharedArray),
    CaptureBytes("string-in-int-array", true, 0, names, fields, StringInIntArray()),
    CaptureBytes("char-4byte", true, 0, names, fields, CharFourByte()),
    Capture("widened-int", false, 0, names, fields, WidenedInt),
    Capture("slot-string-array", false, 0, names, fields, SlotStringArray),
    CaptureBytes("int-in-object-jagged", true, 0, names, fields, IntInObjectJagged()),
};

var digest = new StringBuilder();
using (var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256))
{
    foreach (CaseRow row in rows)
        hash.AppendData(Encoding.UTF8.GetBytes(row.text));
    foreach (byte b in hash.GetHashAndReset())
        digest.Append(b.ToString("x2"));
}

Directory.CreateDirectory(args[0]);
var json = new JsonSerializerOptions { WriteIndented = true };
File.WriteAllText(
    Path.Combine(args[0], "cases.json"),
    JsonSerializer.Serialize(new CaseFile { runtime = Pins.Runtime, pin = Pins.Pin, cases = rows }, json) + "\n");
File.WriteAllText(
    Path.Combine(args[0], "digest.json"),
    JsonSerializer.Serialize(new DigestFile
    {
        runtime = Pins.Runtime,
        pin = Pins.Pin,
        digest = digest.ToString(),
        cases = rows.Count,
    }, json) + "\n");
Console.WriteLine(rows.Count + " cases " + digest);
return 0;

static void Shared(XMRInstArrays arrays)
{
    string shared = "shared";
    object inner = Lsl.ListOf(Lsl.Integer(7), Lsl.Float(1.5), shared);
    object outer = Lsl.ListOf(inner, Lsl.String("key"), Lsl.Vec(1, 2, 3), Lsl.Rot(0, 0, 0, 1));
    Set(arrays, "iarChars", new[] { 'A', 'é' });
    Set(arrays, "iarFloats", new[] { 0d, -0d, 1.5d, double.NaN, double.PositiveInfinity, double.NegativeInfinity });
    Set(arrays, "iarIntegers", new[] { int.MinValue, 0, 42 });
    Set(arrays, "iarLists", Lsl.ArrayOf(Lsl.ListType, outer, outer));
    Set(arrays, "iarObjects", new object[] { shared, outer, 1.5f, 42, Lsl.Integer(7), Lsl.Float(1.5) });
    Set(arrays, "iarRotations", Lsl.ArrayOf(Lsl.RotationType, Lsl.Rot(0, 0, 0, 1)));
    Set(arrays, "iarStrings", new[] { "plain", null, shared });
    Set(arrays, "iarVectors", Lsl.ArrayOf(Lsl.VectorType, Lsl.Vec(1, 2, 3)));
}

static void EmptyIntArray(XMRInstArrays arrays)
{
    Set(arrays, "iarIntegers", new int[0]);
    Set(arrays, "iarStrings", new[] { "x" });
}

static void Escapes(XMRInstArrays arrays)
{
    Set(arrays, "iarStrings", new[] { "a\"b\\c\n" });
}

static void AfterEmpty(XMRInstArrays arrays)
{
    string shared = "s";
    object list = Lsl.ListOf(Lsl.Integer(1), shared);
    Set(arrays, "iarLists", Lsl.ArrayOf(Lsl.ListType, list));
    Set(arrays, "iarObjects", new object[] { list, shared });
}

static void SelfList(XMRInstArrays arrays)
{
    object[] data = new object[1];
    object self = Activator.CreateInstance(Lsl.ListType, new object[] { data });
    data[0] = self;
    Set(arrays, "iarLists", Lsl.ArrayOf(Lsl.ListType, self));
}

static void NullInList(XMRInstArrays arrays)
{
    object list = Activator.CreateInstance(Lsl.ListType, new object[] { new object[] { null } });
    Set(arrays, "iarLists", Lsl.ArrayOf(Lsl.ListType, list));
}

static void BoolInObjects(XMRInstArrays arrays)
{
    Set(arrays, "iarObjects", new object[] { true });
}

static void EqualStrings(XMRInstArrays arrays)
{
    // Two separately allocated copies of "x". migrateOutObjects is a
    // Dictionary<object, int> and System.String compares by value, so the
    // pinned sender emits the string once and a back-reference for the copy.
    Set(arrays, "iarStrings", new[] { new string('x', 1), string.Concat("x", "") });
}

static void SharedArray(XMRInstArrays arrays)
{
    // The same string[] in the strings slot and inside iarObjects. The
    // pinned sender emits a back-reference for the strings slot, and
    // RecvArrays accepts it: iarStrings is iarObjects[0].
    string[] shared = { "x" };
    Set(arrays, "iarStrings", shared);
    Set(arrays, "iarObjects", new object[] { shared });
}

static byte[] WrongSlot()
{
    // A char[] in the integers slot, then the seven slots after it.
    // RecvArrays casts that slot to int[]. The tail is there so a reader
    // that skips the cast still reaches the end of the blob.
    return new byte[]
    {
        0, 0, 0,
        9, 2, (byte)'c', (byte)'h',
        1, 0, 0, 0,
        20, (byte)'A',
        0, 0, 0, 0, 0, 0, 0,
    };
}

static byte[] LslKeyInt()
{
    // LSLKEY whose inner value is SYSINT, inside an ob[] in iarObjects.
    // At the top level the slot check would refuse the key before the cast.
    return new byte[]
    {
        0, 0, 0, 0, 0,
        9, 2, (byte)'o', (byte)'b',
        1, 0, 0, 0,
        4, 12, 0, 0, 0, 0,
        0, 0, 0, 0, 0,
    };
}

static byte[] UnknownCode()
{
    // SYSARRAY whose type code is not in String2SysType. The length follows,
    // then ten null slots, so a reader that skips the type check can finish.
    return new byte[]
    {
        9, 2, (byte)'z', (byte)'z',
        0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    };
}

static byte[] StringInIntArray()
{
    // An ob[] whose element is an int[] holding a string. RecvObjValue
    // stores elements with Array.SetValue, which raises on the string.
    return new byte[]
    {
        0, 0, 0, 0, 0,
        9, 2, (byte)'o', (byte)'b',
        1, 0, 0, 0,
        9, 2, (byte)'i', (byte)'n',
        1, 0, 0, 0,
        13, 1, (byte)'x',
        0, 0, 0, 0, 0,
    };
}

static byte[] CharFourByte()
{
    // A SYSCHAR whose four UTF-8 bytes are one code point past U+FFFF, in
    // the chars slot. BinaryReader.ReadChar raises ArgumentException on
    // those bytes.
    return new byte[]
    {
        0,
        9, 2, (byte)'c', (byte)'h',
        1, 0, 0, 0,
        20, 0xF0, 0x9F, 0xA6, 0x80,
        0, 0, 0, 0, 0, 0, 0, 0, 0,
    };
}

static void WidenedInt(XMRInstArrays arrays)
{
    // An int[] a char was stored in with Array.SetValue and a null in.
    // SetValue widens the char to int 65 and stores the null as the
    // default; the pinned sender reads the typed array back
    // (XMRInstAbstract.cs 1673), so the elements leave as the stored
    // ints, not as a SYSCHAR or a null tag.
    int[] ints = new int[2];
    ints.SetValue('A', 0);
    ints.SetValue(null, 1);
    Set(arrays, "iarIntegers", ints);
}

static void SlotStringArray(XMRInstArrays arrays)
{
    // A string[] in the objects slot. RecvArrays casts the slot with
    // (object[])recver() (XMRInstAbstract.cs 230) and array covariance
    // lets a string[] pass that cast, so the pinned sender writes the
    // slot with its own element type and the pinned reader restores it
    // with its string-array type intact.
    Set(arrays, "iarObjects", new[] { "x" });
}

static byte[] IntInObjectJagged()
{
    // An ob[] whose element is an ob[] holding an int[]. RecvObjValue
    // stores elements with Array.SetValue (XMRInstAbstract.cs 1927), and
    // array covariance needs a reference element type: int is not one, so
    // the int[] is not an object[] and the typed assignment raises
    // InvalidCastException.
    return new byte[]
    {
        0, 0, 0, 0, 0,
        9, 2, (byte)'o', (byte)'b',
        1, 0, 0, 0,
        9, 4, (byte)'o', (byte)'b', (byte)'[', (byte)']',
        1, 0, 0, 0,
        9, 2, (byte)'i', (byte)'n',
        1, 0, 0, 0,
        12, 1, 0, 0, 0,
        0, 0, 0, 0, 0,
    };
}

static byte[] BadUtf8()
{
    // iarStrings. ReadString replaces each ill-formed subsequence with U+FFFD.
    return new byte[]
    {
        0, 0, 0, 0, 0, 0, 0,
        9, 2, (byte)'s', (byte)'t',
        1, 0, 0, 0,
        13, 6,
        0x61, 0xFF, 0x62, 0x80, 0xC3, 0xA9,
        0, 0, 0,
    };
}

static void Set(XMRInstArrays arrays, string name, object value)
{
    FieldInfo field = typeof(XMRInstArrays).GetField(name);
    if (field is null)
        throw new MissingFieldException(typeof(XMRInstArrays).FullName, name);
    field.SetValue(arrays, value);
}

static CaseRow Capture(string name, bool refusal, int lead, string[] names, string[] fields, Action<XMRInstArrays> fill)
{
    (XMRInstAbstract inst, XMRInstArrays arrays) = Fresh();
    fill(arrays);
    byte[] bytes = Send(inst, arrays, lead);
    return Receive(name, refusal, lead, names, fields, bytes);
}

static CaseRow CaptureBytes(string name, bool refusal, int lead, string[] names, string[] fields, byte[] bytes)
{
    return Receive(name, refusal, lead, names, fields, bytes);
}

// The --receive mode: hand bytes another program wrote to the pin's
// RecvArrays. written.json holds {name, lead, refusal, hex} rows; the reply
// is received.json, one {name, text} per row, the text RecvArrays printed or
// the refusal it threw. A row marked refusal must be refused and one not
// marked must be accepted; either mismatch fails the run, the way capture
// mode does.

static int ReceiveFiles(string writtenDir, string outputDir, string[] names, string[] fields)
{
    // The input is bounded before the allocation: the manifest at 64 MiB, the
    // case count at 64, and each case's hex at twice the 8 MiB snapshot cap
    // (yengine.migrate-bytes, docs/LIMITS.md), hex being two characters per
    // byte. Both file bounds are yengine.values-file-bytes. The manifest comes
    // from one open stream and the read stops at the cap, so a file that grows
    // between the check and the read cannot push the bytes past the bound;
    // the parse stops at the 65th row, so no row past the case cap is ever
    // allocated. A row that is null or has no name or no hex field fails the
    // run before it is measured or decoded, the way an empty manifest does,
    // and a manifest that is not valid JSON fails with the file named instead
    // of a stack trace.
    const long MaxManifestBytes = 64 * 1024 * 1024;
    const int MaxCases = 64;
    const long MaxBlobHexChars = 2L * 8 * 1024 * 1024;

    string manifestPath = Path.Combine(writtenDir, "written.json");
    byte[] manifest;
    try
    {
        using var stream = new FileStream(manifestPath, FileMode.Open, FileAccess.Read, FileShare.Read);
        using var buffer = new MemoryStream();
        byte[] chunk = new byte[1 << 16];
        int read;
        while ((read = stream.Read(chunk, 0, chunk.Length)) > 0)
        {
            if (buffer.Length + read > MaxManifestBytes)
            {
                Console.Error.WriteLine("yengine.values-file-bytes: " + manifestPath + " is past the "
                    + MaxManifestBytes + " byte cap");
                return 1;
            }
            buffer.Write(chunk, 0, read);
        }
        manifest = buffer.ToArray();
    }
    catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
    {
        Console.Error.WriteLine("could not read " + manifestPath + ": " + ex.Message);
        return 1;
    }

    var rows = new List<ReceivedRow>();
    bool closed;
    try
    {
        var json = new Utf8JsonReader(manifest);
        closed = false;
        if (!json.Read() || json.TokenType != JsonTokenType.StartArray)
        {
            Console.Error.WriteLine(manifestPath + " holds no cases");
            return 1;
        }
        while (json.Read())
        {
            if (json.TokenType == JsonTokenType.EndArray)
            {
                closed = true;
                break;
            }
            if (rows.Count == MaxCases)
            {
                Console.Error.WriteLine("yengine.values-file-bytes: " + manifestPath + " holds more than "
                    + MaxCases + " cases, past the " + MaxCases + " case cap");
                return 1;
            }
            WrittenRow row;
            try
            {
                row = JsonSerializer.Deserialize<WrittenRow>(ref json);
            }
            // The reader's own exception type is not public in the net10.0
            // reference assemblies, so the truncated case is told from the
            // runtime type name.
            catch (JsonException ex) when (ex.GetType().Name == "JsonReaderException")
            {
                Console.Error.WriteLine(manifestPath + " is truncated or malformed");
                return 1;
            }
            catch (JsonException)
            {
                Console.Error.WriteLine(manifestPath + " holds a row that is not a complete JSON object");
                return 1;
            }
            if (row is null || row.name is null || row.hex is null)
            {
                Console.Error.WriteLine(manifestPath + " holds a case without a name or a hex field");
                return 1;
            }
            if (row.hex.Length > MaxBlobHexChars)
            {
                Console.Error.WriteLine("yengine.migrate-bytes: " + row.name + " holds "
                    + row.hex.Length + " hex characters, past twice the 8 MiB snapshot cap");
                return 1;
            }
            byte[] bytes;
            try
            {
                bytes = Convert.FromHexString(row.hex);
            }
            catch (FormatException)
            {
                Console.Error.WriteLine(row.name + ": hex is not hex");
                return 1;
            }
            CaseRow received = Receive(row.name, row.refusal, row.lead, names, fields, bytes);
            rows.Add(new ReceivedRow { name = received.name, text = received.text });
        }
    }
    catch (JsonException ex) when (ex.GetType().Name == "JsonReaderException")
    {
        Console.Error.WriteLine(manifestPath + " is truncated or malformed");
        return 1;
    }
    catch (JsonException)
    {
        Console.Error.WriteLine(manifestPath + " holds a manifest that is not valid JSON");
        return 1;
    }
    if (!closed)
    {
        Console.Error.WriteLine(manifestPath + " is truncated");
        return 1;
    }
    if (rows.Count == 0)
    {
        Console.Error.WriteLine(manifestPath + " holds no cases");
        return 1;
    }
    Directory.CreateDirectory(outputDir);
    var options = new JsonSerializerOptions { WriteIndented = true };
    File.WriteAllText(
        Path.Combine(outputDir, "received.json"),
        JsonSerializer.Serialize(new ReceivedFile { runtime = Pins.Runtime, pin = Pins.Pin, cases = rows }, options) + "\n");
    Console.WriteLine(rows.Count + " received");
    return 0;
}

static (XMRInstAbstract, XMRInstArrays) Fresh()
{
    Type bare = EmitBare();
    XMRInstAbstract inst = (XMRInstAbstract)RuntimeHelpers.GetUninitializedObject(bare);
    XMRInstArrays arrays = new XMRInstArrays(inst);
    typeof(XMRInstAbstract).GetField("glblVars").SetValue(inst, arrays);
    return (inst, arrays);
}

static byte[] Send(XMRInstAbstract inst, XMRInstArrays arrays, int lead)
{
    FieldInfo writerField = Need("migrateOutWriter");
    FieldInfo objectsField = Need("migrateOutObjects");
    FieldInfo listsField = Need("migrateOutLists");
    using var stream = new MemoryStream();
    using (var writer = new BinaryWriter(stream, Encoding.UTF8, leaveOpen: true))
    {
        writerField.SetValue(inst, writer);
        objectsField.SetValue(inst, Activator.CreateInstance(objectsField.FieldType));
        listsField.SetValue(inst, Activator.CreateInstance(listsField.FieldType));
        MethodInfo send = typeof(XMRInstAbstract).GetMethod("SendObjValue");
        if (send is null)
            throw new MissingMethodException(typeof(XMRInstAbstract).FullName, "SendObjValue");
        for (int i = 0; i < lead; i++)
            send.Invoke(inst, new object[] { Array.Empty<object>() });
        Type sender = typeof(XMRInstArrays).GetNestedType("Sender");
        Delegate callback = Delegate.CreateDelegate(sender, inst, send);
        arrays.SendArrays((XMRInstArrays.Sender)callback);
        writer.Flush();
    }
    return stream.ToArray();
}

static CaseRow Receive(string name, bool refusal, int lead, string[] names, string[] fields, byte[] bytes)
{
    (XMRInstAbstract inst, XMRInstArrays fresh) = Fresh();
    FieldInfo heap = typeof(XMRInstAbstract).GetField("heapLimit", BindingFlags.Instance | BindingFlags.NonPublic);
    if (heap is null)
        throw new MissingFieldException(typeof(XMRInstAbstract).FullName, "heapLimit");
    heap.SetValue(inst, int.MaxValue);
    FieldInfo readerField = Need("migrateInReader");
    FieldInfo inObjectsField = Need("migrateInObjects");
    using var stream = new MemoryStream(bytes);
    using var reader = new BinaryReader(stream, Encoding.UTF8, leaveOpen: true);
    readerField.SetValue(inst, reader);
    inObjectsField.SetValue(inst, Activator.CreateInstance(inObjectsField.FieldType));
    Type recverType = typeof(XMRInstArrays).GetNestedType("Recver");
    MethodInfo recv = typeof(XMRInstAbstract).GetMethod("RecvObjValue");
    if (recv is null || recverType is null)
        throw new MissingMethodException(typeof(XMRInstAbstract).FullName, "RecvObjValue");
    var recver = (XMRInstArrays.Recver)Delegate.CreateDelegate(recverType, inst, recv);
    for (int i = 0; i < lead; i++)
        recver();
    try
    {
        fresh.RecvArrays(recver);
    }
    catch (Exception ex) when (ex is not InvalidOperationException)
    {
        if (!refusal)
            throw new InvalidOperationException(name + " was refused: " + ex.GetType().Name, ex);
        return new CaseRow
        {
            name = name,
            bytes = Convert.ToHexString(bytes).ToLowerInvariant(),
            text = "refused " + ex.GetType().Name + "\n",
            lead = lead,
        };
    }
    if (refusal)
        throw new InvalidOperationException(name + " was accepted");
    try
    {
        reader.ReadByte();
        throw new InvalidOperationException(name + " has trailing bytes");
    }
    catch (EndOfStreamException)
    {
    }

    var printer = new Printer();
    var text = new StringBuilder();
    for (int i = 0; i < names.Length; i++)
    {
        FieldInfo field = typeof(XMRInstArrays).GetField(fields[i]);
        if (field is null)
            throw new MissingFieldException(typeof(XMRInstArrays).FullName, fields[i]);
        text.Append(names[i]);
        text.Append(' ');
        printer.Write(text, field.GetValue(fresh));
        text.Append('\n');
    }
    return new CaseRow
    {
        name = name,
        bytes = Convert.ToHexString(bytes).ToLowerInvariant(),
        text = text.ToString(),
        lead = lead,
    };
}

static Type EmitBare()
{
    AssemblyBuilder assembly = AssemblyBuilder.DefineDynamicAssembly(new AssemblyName("FerroanValuesBare"), AssemblyBuilderAccess.Run);
    ModuleBuilder module = assembly.DefineDynamicModule("Bare");
    TypeBuilder type = module.DefineType("BareInstance", TypeAttributes.Public | TypeAttributes.Sealed, typeof(XMRInstAbstract));
    const BindingFlags scope = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
    foreach (MethodInfo method in typeof(XMRInstAbstract).GetMethods(scope))
    {
        if (!method.IsAbstract)
            continue;
        ParameterInfo[] parameters = method.GetParameters();
        var types = new Type[parameters.Length];
        for (int i = 0; i < parameters.Length; i++)
            types[i] = parameters[i].ParameterType;
        MethodBuilder built = type.DefineMethod(
            method.Name,
            MethodAttributes.Public | MethodAttributes.Virtual | MethodAttributes.HideBySig | MethodAttributes.ReuseSlot,
            method.ReturnType,
            types);
        ILGenerator il = built.GetILGenerator();
        if (method.ReturnType != typeof(void))
        {
            if (method.ReturnType.IsValueType)
            {
                LocalBuilder local = il.DeclareLocal(method.ReturnType);
                il.Emit(OpCodes.Ldloca, local);
                il.Emit(OpCodes.Initobj, method.ReturnType);
                il.Emit(OpCodes.Ldloc, local);
            }
            else
                il.Emit(OpCodes.Ldnull);
        }
        il.Emit(OpCodes.Ret);
        type.DefineMethodOverride(built, method);
    }
    return type.CreateType();
}

static FieldInfo Need(string name)
{
    FieldInfo field = typeof(XMRInstAbstract).GetField(name, BindingFlags.Instance | BindingFlags.NonPublic);
    if (field is null)
        throw new MissingFieldException(typeof(XMRInstAbstract).FullName, name);
    return field;
}

static string FerroanRef()
{
    string env = Environment.GetEnvironmentVariable("FERROAN_REF");
    if (!string.IsNullOrEmpty(env))
        return env;
    string home = Environment.GetEnvironmentVariable("HOME");
    if (!string.IsNullOrEmpty(home))
        return Path.Combine(home, "Git", "reference");
    throw new InvalidOperationException("Set FERROAN_REF to the parent of the OpenSim-Tranquillity checkout.");
}

static string Git(string repo, params string[] gitArgs)
{
    var start = new ProcessStartInfo("git")
    {
        RedirectStandardOutput = true,
        RedirectStandardError = true,
        UseShellExecute = false,
    };
    start.ArgumentList.Add("-C");
    start.ArgumentList.Add(repo);
    foreach (string arg in gitArgs)
        start.ArgumentList.Add(arg);
    using Process process = Process.Start(start);
    string stdout = process.StandardOutput.ReadToEnd().Trim();
    string stderr = process.StandardError.ReadToEnd().Trim();
    process.WaitForExit();
    if (process.ExitCode != 0)
        throw new InvalidOperationException("git " + string.Join(' ', gitArgs) + " failed: " + stderr);
    return stdout;
}

static class Lsl
{
    public static Type ListType;
    public static Type IntegerType;
    public static Type FloatType;
    public static Type StringType;
    public static Type VectorType;
    public static Type RotationType;

    public static void Load()
    {
        Assembly shared = typeof(XMRInstAbstract).Assembly.GetReferencedAssemblies()
            .Where(name => name.Name == "OpenSim.Region.ScriptEngine.Shared")
            .Select(Assembly.Load)
            .Single();
        ListType = Need(shared, "list");
        IntegerType = Need(shared, "LSLInteger");
        FloatType = Need(shared, "LSLFloat");
        StringType = Need(shared, "LSLString");
        VectorType = Need(shared, "Vector3");
        RotationType = Need(shared, "Quaternion");
    }

    public static object Integer(int value) => Activator.CreateInstance(IntegerType, value);
    public static object Float(double value) => Activator.CreateInstance(FloatType, value);
    public static object String(string value) => Activator.CreateInstance(StringType, value);
    public static object Vec(double x, double y, double z) => Activator.CreateInstance(VectorType, x, y, z);
    public static object Rot(double x, double y, double z, double s) => Activator.CreateInstance(RotationType, x, y, z, s);
    public static object ListOf(params object[] items) => Activator.CreateInstance(ListType, new object[] { items });

    public static Array ArrayOf(Type type, params object[] items)
    {
        Array array = System.Array.CreateInstance(type, items.Length);
        for (int i = 0; i < items.Length; i++)
            array.SetValue(items[i], i);
        return array;
    }

    static Type Need(Assembly assembly, string name)
    {
        Type type = assembly.GetType("OpenSim.Region.ScriptEngine.Shared.LSL_Types+" + name);
        if (type is null)
            throw new InvalidOperationException("missing LSL type " + name);
        return type;
    }
}

sealed class Printer
{
    readonly Dictionary<object, int> ids = new Dictionary<object, int>(new RefEq());
    int next;

    public void Write(StringBuilder text, object value)
    {
        if (value is null)
        {
            text.Append("null");
            return;
        }
        if (Lsl.IntegerType.IsInstanceOfType(value))
        {
            text.Append("(lslint ");
            text.Append(((int)Field(value, "value")).ToString(System.Globalization.CultureInfo.InvariantCulture));
            text.Append(')');
            return;
        }
        if (Lsl.FloatType.IsInstanceOfType(value))
        {
            text.Append("(lslfloat ");
            Hex64(text, (double)Field(value, "value"));
            text.Append(')');
            return;
        }
        if (value is double number)
        {
            Float64(text, number);
            return;
        }
        if (value is float single)
        {
            Float32(text, single);
            return;
        }
        if (value is int whole)
        {
            text.Append("(i32 ");
            text.Append(whole.ToString(System.Globalization.CultureInfo.InvariantCulture));
            text.Append(')');
            return;
        }
        if (value is bool flag)
        {
            text.Append(flag ? "(bool 1)" : "(bool 0)");
            return;
        }
        if (value is char character)
        {
            text.Append("(char ");
            text.Append(((uint)character).ToString("X"));
            text.Append(')');
            return;
        }
        if (Lsl.StringType.IsInstanceOfType(value))
        {
            text.Append("(lslstr ");
            Write(text, Field(value, "m_string"));
            text.Append(')');
            return;
        }
        if (Lsl.VectorType.IsInstanceOfType(value))
        {
            text.Append("(vec ");
            Hex64(text, (double)Field(value, "x"));
            text.Append(' ');
            Hex64(text, (double)Field(value, "y"));
            text.Append(' ');
            Hex64(text, (double)Field(value, "z"));
            text.Append(')');
            return;
        }
        if (Lsl.RotationType.IsInstanceOfType(value))
        {
            text.Append("(rot ");
            Hex64(text, (double)Field(value, "x"));
            text.Append(' ');
            Hex64(text, (double)Field(value, "y"));
            text.Append(' ');
            Hex64(text, (double)Field(value, "z"));
            text.Append(' ');
            Hex64(text, (double)Field(value, "s"));
            text.Append(')');
            return;
        }
        if (value is string textValue)
        {
            StringNode(text, textValue);
            return;
        }
        if (Lsl.ListType.IsInstanceOfType(value))
        {
            ListNode(text, value);
            return;
        }
        if (value is Array array)
        {
            ArrayNode(text, array);
            return;
        }
        throw new InvalidOperationException("unlisted received type " + value.GetType().FullName);
    }

    void StringNode(StringBuilder text, string value)
    {
        if (Seen(text, value))
            return;
        int id = Take(value);
        text.Append("(str ");
        text.Append(id.ToString(System.Globalization.CultureInfo.InvariantCulture));
        text.Append(" \"");
        foreach (char character in value)
        {
            if (character == '\\')
                text.Append("\\\\");
            else if (character == '"')
                text.Append("\\\"");
            else if (character < 0x20)
            {
                text.Append("\\u");
                text.Append(((uint)character).ToString("X4"));
            }
            else
                text.Append(character);
        }
        text.Append("\")");
    }

    void ListNode(StringBuilder text, object value)
    {
        if (Seen(text, value))
            return;
        int id = Take(value);
        text.Append("(list ");
        text.Append(id.ToString(System.Globalization.CultureInfo.InvariantCulture));
        object[] data = (object[])Prop(value, "Data");
        if (data is not null)
        {
            foreach (object child in data)
            {
                text.Append(' ');
                Write(text, child);
            }
        }
        text.Append(')');
    }

    void ArrayNode(StringBuilder text, Array value)
    {
        if (Seen(text, value))
            return;
        int id = Take(value);
        text.Append("(arr ");
        text.Append(id.ToString(System.Globalization.CultureInfo.InvariantCulture));
        text.Append(' ');
        text.Append(TypeCode(value.GetType()));
        for (int i = 0; i < value.Length; i++)
        {
            text.Append(' ');
            Write(text, value.GetValue(i));
        }
        text.Append(')');
    }

    bool Seen(StringBuilder text, object value)
    {
        if (!ids.TryGetValue(value, out int id))
            return false;
        text.Append("(ref ");
        text.Append(id.ToString(System.Globalization.CultureInfo.InvariantCulture));
        text.Append(')');
        return true;
    }

    int Take(object value)
    {
        int id = next;
        next++;
        ids.Add(value, id);
        return id;
    }

    static object Field(object value, string name)
    {
        FieldInfo field = value.GetType().GetField(name);
        if (field is null)
            throw new MissingFieldException(value.GetType().FullName, name);
        return field.GetValue(value);
    }

    static object Prop(object value, string name)
    {
        PropertyInfo property = value.GetType().GetProperty(name);
        if (property is null)
            throw new MissingMemberException(value.GetType().FullName, name);
        return property.GetValue(value);
    }

    static void Float64(StringBuilder text, double value)
    {
        text.Append("(f64 ");
        Hex64(text, value);
        text.Append(')');
    }

    static void Float32(StringBuilder text, float value)
    {
        text.Append("(f32 ");
        uint bits = unchecked((uint)BitConverter.SingleToInt32Bits(value));
        text.Append(bits.ToString("X8"));
        text.Append(')');
    }

    static void Hex64(StringBuilder text, double value)
    {
        ulong bits = unchecked((ulong)BitConverter.DoubleToInt64Bits(value));
        text.Append(bits.ToString("X16"));
    }

    static string TypeCode(Type type)
    {
        if (type.IsArray)
        {
            if (type.GetArrayRank() != 1)
                throw new InvalidOperationException("unlisted array " + type.FullName);
            return TypeCode(type.GetElementType()) + "[]";
        }
        if (type == typeof(bool))
            return "bo";
        if (type == typeof(char))
            return "ch";
        if (type == typeof(Delegate))
            return "de";
        if (type == typeof(double))
            return "do";
        if (type == typeof(float))
            return "fl";
        if (type == typeof(int))
            return "in";
        if (type == Lsl.ListType)
            return "li";
        if (type == typeof(object))
            return "ob";
        if (type == Lsl.RotationType)
            return "ro";
        if (type == typeof(XMRSDTypeClObj))
            return "sc";
        if (type == typeof(string))
            return "st";
        if (type == Lsl.VectorType)
            return "ve";
        if (type == typeof(XMR_Array))
            return "xa";
        throw new InvalidOperationException("unlisted element " + type.FullName);
    }
}

sealed class RefEq : IEqualityComparer<object>
{
    public new bool Equals(object left, object right) => ReferenceEquals(left, right);
    public int GetHashCode(object value) => RuntimeHelpers.GetHashCode(value);
}

static class Pins
{
    public const string Pin = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";
    public const string Runtime = "10.0.14";
}

sealed class CaseFile
{
    public string runtime { get; set; }
    public string pin { get; set; }
    public List<CaseRow> cases { get; set; }
}

sealed class CaseRow
{
    public string name { get; set; }
    public int lead { get; set; }
    public string bytes { get; set; }
    public string text { get; set; }
}

sealed class DigestFile
{
    public string runtime { get; set; }
    public string pin { get; set; }
    public string digest { get; set; }
    public int cases { get; set; }
}

sealed class WrittenRow
{
    public string name { get; set; }
    public int lead { get; set; }
    public bool refusal { get; set; }
    public string hex { get; set; }
}

sealed class ReceivedRow
{
    public string name { get; set; }
    public string text { get; set; }
}

sealed class ReceivedFile
{
    public string runtime { get; set; }
    public string pin { get; set; }
    public List<ReceivedRow> cases { get; set; }
}

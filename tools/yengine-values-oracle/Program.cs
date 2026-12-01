// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls the pinned SendArrays and RecvObjValue. The C# source is not copied.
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

if (args.Length != 1)
{
    Console.Error.WriteLine("usage: yengine-values-oracle <output-directory>");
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

var rows = new List<CaseRow>
{
    Capture("shared", names, Shared),
    Capture("empty-int-array", names, EmptyIntArray),
    Capture("self-array", names, SelfArray),
    Capture("self-list", names, SelfList),
    Capture("escapes", names, Escapes),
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
    object inner = Lsl.ListOf(Lsl.Integer(7), shared);
    object outer = Lsl.ListOf(inner, Lsl.String("key"), Lsl.Vec(1, 2, 3), Lsl.Rot(0, 0, 0, 1), null);
    Set(arrays, "iarChars", new[] { 'A', 'é' });
    Set(arrays, "iarFloats", new[] { 0d, -0d, 1.5d, double.NaN, double.PositiveInfinity, double.NegativeInfinity });
    Set(arrays, "iarIntegers", new[] { int.MinValue, 0, 42 });
    Set(arrays, "iarLists", Lsl.ArrayOf(Lsl.ListType, outer, outer));
    Set(arrays, "iarObjects", new object[] { shared, outer, true, 1.5f });
    Set(arrays, "iarRotations", Lsl.ArrayOf(Lsl.RotationType, Lsl.Rot(0, 0, 0, 1)));
    Set(arrays, "iarStrings", new[] { "plain", null, shared });
    Set(arrays, "iarVectors", Lsl.ArrayOf(Lsl.VectorType, Lsl.Vec(1, 2, 3)));
}

static void EmptyIntArray(XMRInstArrays arrays)
{
    Set(arrays, "iarIntegers", new int[0]);
    Set(arrays, "iarStrings", new[] { "x" });
}

static void SelfArray(XMRInstArrays arrays)
{
    object[] box = new object[1];
    box[0] = box;
    Set(arrays, "iarObjects", box);
}

static void SelfList(XMRInstArrays arrays)
{
    object[] data = new object[1];
    object self = Activator.CreateInstance(Lsl.ListType, new object[] { data });
    data[0] = self;
    Set(arrays, "iarLists", Lsl.ArrayOf(Lsl.ListType, self));
}

static void Escapes(XMRInstArrays arrays)
{
    Set(arrays, "iarStrings", new[] { "a\"b\\c\n" });
}

static void Set(XMRInstArrays arrays, string name, object value)
{
    FieldInfo field = typeof(XMRInstArrays).GetField(name);
    if (field is null)
        throw new MissingFieldException(typeof(XMRInstArrays).FullName, name);
    field.SetValue(arrays, value);
}

static CaseRow Capture(string name, string[] names, Action<XMRInstArrays> fill)
{
    Type bare = EmitBare();
    XMRInstAbstract inst = (XMRInstAbstract)RuntimeHelpers.GetUninitializedObject(bare);
    XMRInstArrays arrays = new XMRInstArrays(inst);
    typeof(XMRInstAbstract).GetField("glblVars").SetValue(inst, arrays);
    fill(arrays);

    FieldInfo writerField = Need("migrateOutWriter");
    FieldInfo objectsField = Need("migrateOutObjects");
    FieldInfo listsField = Need("migrateOutLists");
    FieldInfo readerField = Need("migrateInReader");
    FieldInfo inObjectsField = Need("migrateInObjects");

    using var stream = new MemoryStream();
    using (var writer = new BinaryWriter(stream, Encoding.UTF8, leaveOpen: true))
    {
        writerField.SetValue(inst, writer);
        objectsField.SetValue(inst, Activator.CreateInstance(objectsField.FieldType));
        listsField.SetValue(inst, Activator.CreateInstance(listsField.FieldType));
        Type sender = typeof(XMRInstArrays).GetNestedType("Sender");
        MethodInfo send = typeof(XMRInstAbstract).GetMethod("SendObjValue");
        Delegate callback = Delegate.CreateDelegate(sender, inst, send);
        arrays.SendArrays((XMRInstArrays.Sender)callback);
        writer.Flush();
    }
    byte[] bytes = stream.ToArray();

    stream.Position = 0;
    using var reader = new BinaryReader(stream, Encoding.UTF8, leaveOpen: true);
    readerField.SetValue(inst, reader);
    inObjectsField.SetValue(inst, Activator.CreateInstance(inObjectsField.FieldType));
    MethodInfo recv = typeof(XMRInstAbstract).GetMethod("RecvObjValue");
    var received = new object[names.Length];
    for (int i = 0; i < names.Length; i++)
        received[i] = recv.Invoke(inst, null);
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
        text.Append(names[i]);
        text.Append(' ');
        printer.Write(text, received[i]);
        text.Append('\n');
    }
    return new CaseRow { name = name, bytes = Convert.ToHexString(bytes).ToLowerInvariant(), text = text.ToString() };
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
            text.Append("(i32 ");
            text.Append(((int)Field(value, "value")).ToString(System.Globalization.CultureInfo.InvariantCulture));
            text.Append(')');
            return;
        }
        if (Lsl.FloatType.IsInstanceOfType(value))
        {
            Float64(text, (double)Field(value, "value"));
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
        if (!type.IsArray || type.GetArrayRank() != 1)
            throw new InvalidOperationException("unlisted array " + type.FullName);
        Type element = type.GetElementType();
        string code = element == typeof(bool) ? "bo"
            : element == typeof(char) ? "ch"
            : element == typeof(double) ? "do"
            : element == typeof(float) ? "fl"
            : element == typeof(int) ? "in"
            : element == Lsl.ListType ? "li"
            : element == typeof(object) ? "ob"
            : element == Lsl.RotationType ? "ro"
            : element == typeof(string) ? "st"
            : element == Lsl.VectorType ? "ve"
            : null;
        if (code is null)
            throw new InvalidOperationException("unlisted element " + element.FullName);
        return code + "[]";
    }
}

sealed class RefEq : IEqualityComparer<object>
{
    public new bool Equals(object left, object right) => ReferenceEquals(left, right);
    public int GetHashCode(object value) => RuntimeHelpers.GetHashCode(value);
}

static class Pins
{
    public const string Pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4";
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

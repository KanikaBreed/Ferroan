// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later
//
// New Ferroan code. It calls the pinned YEngine compiler, SendArrays and
// RecvArrays. The C# source is not copied.
//
// It compiles the case script at the pin, reads the global map the compiled
// object records, fills the eleven arrays at those slots, sends the arrays
// through SendArrays and reads them back through RecvArrays. The fixture
// carries the object bytes, the arrays SendArrays wrote, the values RecvArrays
// left in the arrays (the held text) and the say the script is expected to
// record once those values are loaded into its globals.

using System.Diagnostics;
using System.Globalization;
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
    Console.Error.WriteLine("usage: yengine-globals-oracle <output-directory>");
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

CultureInfo.CurrentCulture = new CultureInfo("en-US");
Lsl.Load();

const string CaseName = "all-types";
const string Source = """
integer gCount = 99;
float gScale = 2.5;
string gLabel = "init";
key gId;
vector gPos = <0, 0, 0>;
quaternion gSpin = <0, 0, 0, 1>;
list gItems = [];
default {
    state_entry() {
        llSay(0, "count=" + (string)gCount
              + ";scale=" + (string)(gScale == 1.5)
              + ";label=" + gLabel
              + ";id=" + (string)gId
              + ";pos=" + (string)(gPos == <1.5, -2.0, 0.25>)
              + ";spin=" + (string)(gSpin == <0, 0, 0.5, 0.5>)
              + ";items=" + (string)llGetListLength(gItems)
              + "," + llList2String(gItems, 0));
    }
}
""";

// The values the snapshot holds, keyed by the global name the compiler
// records. The float, vector and rotation literals below are the literals
// the script compares against; the say projection uses them. The held
// float, vector and rotation values differ from those literals at f64
// precision while rounding to them at f32 precision, so the say the
// fixture records only comes out equal when the load path narrows the
// held values to f32 the way the compiled code's assignments do: the
// encoder's narrowing is exercised on a value where it changes the bits,
// and the held text shows the f64 the script never saw.
const double ScaleLiteral = 1.5d;
const double PosX = 1.5d;
const double PosY = -2.0d;
const double PosZ = 0.25d;
const double SpinX = 0.0d;
const double SpinY = 0.0d;
const double SpinZ = 0.5d;
const double SpinS = 0.5d;

var values = new Dictionary<string, object>(StringComparer.Ordinal)
{
    ["gCount"] = -5,
    ["gScale"] = 1.5000000001d,
    ["gLabel"] = "loaded",
    ["gId"] = "00000000-ffff-ffff-ffff-000000000001",
    ["gPos"] = Lsl.Vec(1.5000000001d, PosY, PosZ),
    ["gSpin"] = Lsl.Rot(SpinX, SpinY, 0.5000000001d, SpinS),
    ["gItems"] = Lsl.ListOf(Lsl.Integer(7), Lsl.String("text")),
};

if (!EnsureInstanceType())
{
    Console.Error.WriteLine("instance type was not created");
    return 1;
}

byte[] obj = Compile(CaseName, Source);
Header header = ReadHeader(obj);

// The slot map the pin's compiler recorded. Every named global must have a
// case value, and every case value must be a named global.
var slots = new Dictionary<string, Global>(StringComparer.Ordinal);
foreach (Global global in header.Globals)
{
    if (!slots.TryAdd(global.Name, global))
    {
        Console.Error.WriteLine("duplicate global " + global.Name);
        return 1;
    }
}
foreach (string name in values.Keys)
{
    if (!slots.ContainsKey(name))
    {
        Console.Error.WriteLine("case value " + name + " is not a compiled global");
        return 1;
    }
}
foreach (Global global in header.Globals)
{
    if (!values.ContainsKey(global.Name))
    {
        Console.Error.WriteLine("compiled global " + global.Name + " has no case value");
        return 1;
    }
}

// Fill the eleven arrays at the recorded slots.
(XMRInstAbstract inst, XMRInstArrays arrays) = Fresh();
Fill(arrays, header, values);
byte[] bytes = Send(inst, arrays);

// Read them back the way LoadScriptState does, and print what the instance
// holds at each named global.
XMRInstArrays held = Recv(bytes);
var printer = new Printer();
var heldText = new StringBuilder();
foreach (Global global in header.Globals)
{
    heldText.Append(global.Name);
    heldText.Append(' ');
    printer.Write(heldText, SlotValue(held, global));
    heldText.Append('\n');
}

// The say the script records once these values are its globals. The float,
// vector and rotation entries are the script's own comparisons: the VM
// compares the f32 the loaded value narrows to against the f32 literal.
string say = ProjectSay(held, slots);

Directory.CreateDirectory(args[0]);
Directory.CreateDirectory(Path.Combine(args[0], "objects"));
File.WriteAllBytes(Path.Combine(args[0], "objects", CaseName + ".yobj"), obj);

// The digest covers the held text and the say, in that order, each followed
// by a newline.
string canonical = heldText.ToString() + "\n" + say + "\n";
using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
hash.AppendData(Encoding.UTF8.GetBytes(canonical));
string hex = Convert.ToHexString(hash.GetHashAndReset()).ToLowerInvariant();

var json = new JsonSerializerOptions { WriteIndented = true };
File.WriteAllText(
    Path.Combine(args[0], "cases.json"),
    JsonSerializer.Serialize(
        new CaseFile
        {
            runtime = Pins.Runtime,
            pin = Pins.Pin,
            cases =
            [
                new CaseRow
                {
                    name = CaseName,
                    source = Source,
                    bytes = Convert.ToHexString(bytes).ToLowerInvariant(),
                    held = heldText.ToString(),
                    say = say,
                },
            ],
        },
        json) + "\n");
File.WriteAllText(
    Path.Combine(args[0], "digest.json"),
    JsonSerializer.Serialize(
        new DigestFile { runtime = Pins.Runtime, pin = Pins.Pin, digest = hex, cases = 1 },
        json) + "\n");
Console.WriteLine("1 case " + hex);
return 0;

static void Fill(XMRInstArrays arrays, Header header, Dictionary<string, object> values)
{
    // One array per field, sized to the highest recorded slot.
    var sized = new Dictionary<string, (Array array, int size)>();
    foreach (Global global in header.Globals)
    {
        if (global.Index < 0)
            throw new InvalidOperationException("negative slot for " + global.Name);
        if (!sized.TryGetValue(global.Type, out (Array array, int size) entry) || entry.size <= global.Index)
        {
            int size = Math.Max(entry.size, global.Index + 1);
            Array array = global.Type switch
            {
                "iarIntegers" => new int[size],
                "iarFloats" => new double[size],
                "iarStrings" => new string[size],
                "iarVectors" => Array.CreateInstance(Lsl.VectorType, size),
                "iarRotations" => Array.CreateInstance(Lsl.RotationType, size),
                "iarLists" => Array.CreateInstance(Lsl.ListType, size),
                _ => throw new InvalidOperationException("global type " + global.Type),
            };
            sized[global.Type] = (array, size);
        }
    }
    foreach (KeyValuePair<string, (Array array, int size)> pair in sized)
    {
        FieldInfo field = typeof(XMRInstArrays).GetField(pair.Key)
            ?? throw new MissingFieldException(typeof(XMRInstArrays).FullName, pair.Key);
        field.SetValue(arrays, pair.Value.array);
    }
    foreach (Global global in header.Globals)
    {
        Array array = sized[global.Type].array;
        array.SetValue(values[global.Name], global.Index);
    }
}

static object SlotValue(XMRInstArrays arrays, Global global)
{
    FieldInfo field = typeof(XMRInstArrays).GetField(global.Type)
        ?? throw new MissingFieldException(typeof(XMRInstArrays).FullName, global.Type);
    Array array = field.GetValue(arrays) as Array
        ?? throw new InvalidOperationException(global.Type + " is not an array");
    return array.GetValue(global.Index);
}

static string ProjectSay(XMRInstArrays held, Dictionary<string, Global> slots)
{
    int count = (int)SlotValue(held, slots["gCount"]);
    double scale = (double)SlotValue(held, slots["gScale"]);
    string label = (string)SlotValue(held, slots["gLabel"]);
    string id = (string)SlotValue(held, slots["gId"]);
    object posValue = SlotValue(held, slots["gPos"]);
    object spinValue = SlotValue(held, slots["gSpin"]);
    object itemsValue = SlotValue(held, slots["gItems"]);

    string scaleEq = F32Eq(scale, ScaleLiteral) ? "1" : "0";
    string posEq = F32Eq((double)Field(posValue, "x"), PosX)
        && F32Eq((double)Field(posValue, "y"), PosY)
        && F32Eq((double)Field(posValue, "z"), PosZ)
        ? "1" : "0";
    string spinEq = F32Eq((double)Field(spinValue, "x"), SpinX)
        && F32Eq((double)Field(spinValue, "y"), SpinY)
        && F32Eq((double)Field(spinValue, "z"), SpinZ)
        && F32Eq((double)Field(spinValue, "s"), SpinS)
        ? "1" : "0";
    object[] data = (object[])Prop(itemsValue, "Data");
    string element;
    if (data[0] is null)
    {
        element = "";
    }
    else if (Lsl.IntegerType.IsInstanceOfType(data[0]))
    {
        element = ((int)Field(data[0], "value")).ToString(CultureInfo.InvariantCulture);
    }
    else if (data[0] is string text)
    {
        element = text;
    }
    else if (Lsl.StringType.IsInstanceOfType(data[0]))
    {
        element = (string)Field(data[0], "m_string") ?? "";
    }
    else
    {
        throw new InvalidOperationException("unlisted list element " + data[0].GetType().FullName);
    }

    return "count=" + count.ToString(CultureInfo.InvariantCulture)
        + ";scale=" + scaleEq
        + ";label=" + label
        + ";id=" + id
        + ";pos=" + posEq
        + ";spin=" + spinEq
        + ";items=" + data.Length.ToString(CultureInfo.InvariantCulture) + "," + element;
}

static bool F32Eq(double held, double literal) => (float)held == (float)literal;

static byte[] Compile(string name, string source)
{
    TokenErrorMessage emsg = (token, message) =>
        throw new InvalidOperationException(name + ": " + message);
    TokenBegin begin = TokenBegin.Construct(name, null, emsg, source, out string hash);
    if (begin == null)
        throw new InvalidOperationException("tokenize failed " + name);
    TokenScript script = ScriptReduce.Reduce(begin);
    if (script == null)
        throw new InvalidOperationException("reduce failed " + name);
    using var mem = new MemoryStream();
    var utf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);
    using (var writer = new BinaryWriter(mem, utf8, leaveOpen: true))
    {
        bool ok = ScriptCodeGen.CodeGen(script, writer, hash);
        if (!ok)
            throw new InvalidOperationException("codegen failed " + name);
    }
    return mem.ToArray();
}

static bool EnsureInstanceType()
{
    if (ScriptCodeGen.xmrInstSuperType != null)
        return true;
    // XMREngine.OneTimeLateInitialization builds this type before any compile.
    // That method needs a scene and the API table. The LSL API field and the
    // method and constant tables below are what a compiled `llSay` call needs;
    // the compiled code never runs here.
    AssemblyName assemblyName = new()
    {
        Name = "XMRInstanceSuperAssembly"
    };
    AssemblyBuilder assemblyBuilder = AssemblyBuilder.DefineDynamicAssembly(assemblyName, AssemblyBuilderAccess.RunAndCollect);
    ModuleBuilder moduleBuilder = assemblyBuilder.DefineDynamicModule("XMRInstanceSuperModule");
    TypeBuilder typeBuilder = moduleBuilder.DefineType("XMRInstanceSuperType", TypeAttributes.Public | TypeAttributes.Class);
    typeBuilder.SetParent(typeof(XMRInstance));
    typeBuilder.DefineField("m_ApiManager_LSL", typeof(XMRLSL_Api), FieldAttributes.Public);
    Type created = typeBuilder.CreateType();
    if (created == null)
        return false;
    ScriptCodeGen.xmrInstSuperType = created;
    ScriptObjWriter.DefineInternalType("xmrsuper", created);
    ScriptObjWriter.DefineInternalType("apimanager_LSL", typeof(XMRLSL_Api));
    FieldInfo fieldInfo = created.GetField("m_ApiManager_LSL");
    ScriptConst.AddInterfaceConstants(null, typeof(XMRLSL_Api).GetFields());
    TokenDeclInline.AddInterfaceMethods(null, typeof(XMRLSL_Api).GetMethods(), fieldInfo);
    return true;
}

static (XMRInstAbstract, XMRInstArrays) Fresh()
{
    Type bare = EmitBare();
    XMRInstAbstract inst = (XMRInstAbstract)RuntimeHelpers.GetUninitializedObject(bare);
    XMRInstArrays arrays = new XMRInstArrays(inst);
    typeof(XMRInstAbstract).GetField("glblVars").SetValue(inst, arrays);
    return (inst, arrays);
}

static byte[] Send(XMRInstAbstract inst, XMRInstArrays arrays)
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
        Type sender = typeof(XMRInstArrays).GetNestedType("Sender");
        Delegate callback = Delegate.CreateDelegate(sender, inst, send);
        arrays.SendArrays((XMRInstArrays.Sender)callback);
        writer.Flush();
    }
    return stream.ToArray();
}

static XMRInstArrays Recv(byte[] bytes)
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
    fresh.RecvArrays(recver);
    return fresh;
}

static Type EmitBare()
{
    AssemblyBuilder assembly = AssemblyBuilder.DefineDynamicAssembly(new AssemblyName("FerroanGlobalsBare"), AssemblyBuilderAccess.Run);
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

// ProjectSay reads the held values the way the printer does.
static object Field(object value, string name) => Printer.Field(value, name);

static object Prop(object value, string name) => Printer.Prop(value, name);

static Header ReadHeader(byte[] bytes)
{
    using var mem = new MemoryStream(bytes, writable: false);
    var utf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);
    using var reader = new BinaryReader(mem, utf8, leaveOpen: true);
    char[] magicChars = reader.ReadChars(ScriptCodeGen.OBJECT_CODE_MAGIC.Length);
    if (new string(magicChars) != ScriptCodeGen.OBJECT_CODE_MAGIC)
        throw new InvalidDataException("bad magic");
    int version = reader.ReadInt32();
    // The pinned reader rejects a foreign version before the hash read
    // (MMRScriptObjCode.cs), and so does the Rust reader the test uses.
    if (version != ScriptCodeGen.COMPILED_VERSION_VALUE)
        throw new InvalidDataException("object version " + version);
    string hash = reader.ReadString();
    int[] sizes = new int[11];
    for (int i = 0; i < sizes.Length; i++)
        sizes[i] = reader.ReadInt32();
    int nStates = reader.ReadInt32();
    if (nStates < 0)
        throw new InvalidDataException("state count");
    var states = new string[nStates];
    for (int i = 0; i < nStates; i++)
        states[i] = reader.ReadString();
    var globals = new List<Global>();
    while (true)
    {
        string name = reader.ReadString();
        if (name.Length == 0)
            break;
        string type = reader.ReadString();
        int index = reader.ReadInt32();
        globals.Add(new Global(name, type, index));
    }
    return new Header(version, hash, sizes, states, globals);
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
        // XMRInstAbstract aliases the array types: LSL_Rotation is
        // LSL_Types.Quaternion (XMRInstAbstract.cs 33-39).
        RotationType = Need(shared, "Quaternion");
    }

    public static object Integer(int value) => Activator.CreateInstance(IntegerType, value);
    public static object Float(double value) => Activator.CreateInstance(FloatType, value);
    public static object String(string value) => Activator.CreateInstance(StringType, value);
    public static object Vec(double x, double y, double z) => Activator.CreateInstance(VectorType, x, y, z);
    public static object Rot(double x, double y, double z, double s) => Activator.CreateInstance(RotationType, x, y, z, s);
    public static object ListOf(params object[] items) => Activator.CreateInstance(ListType, new object[] { items });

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

    public static object Field(object value, string name)
    {
        FieldInfo field = value.GetType().GetField(name);
        if (field is null)
            throw new MissingFieldException(value.GetType().FullName, name);
        return field.GetValue(value);
    }

    public static object Prop(object value, string name)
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
    public string source { get; set; }
    public string bytes { get; set; }
    public string held { get; set; }
    public string say { get; set; }
}

sealed class DigestFile
{
    public string runtime { get; set; }
    public string pin { get; set; }
    public string digest { get; set; }
    public int cases { get; set; }
}

/// One entry of the compiled object's `globalVarNames` list.
sealed class Global
{
    public Global(string name, string type, int index)
    {
        Name = name;
        Type = type;
        Index = index;
    }

    public string Name { get; }
    public string Type { get; }
    public int Index { get; }
}

/// The object header `ReadHeader` walks: magic, version, hash, the eleven
/// array sizes, the state names and the global name, type and index triples.
sealed class Header
{
    public Header(int version, string hash, int[] sizes, string[] states, List<Global> globals)
    {
        Version = version;
        Hash = hash;
        Sizes = sizes;
        States = states;
        Globals = globals;
    }

    public int Version { get; }
    public string Hash { get; }
    public int[] Sizes { get; }
    public string[] States { get; }
    public List<Global> Globals { get; }
}
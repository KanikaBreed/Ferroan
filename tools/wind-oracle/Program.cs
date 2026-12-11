// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Wind oracle for Q570 (P5.81).
//
// Records the pinned C# behavior the Rust wind port is checked against:
//   - the wind LayerData bytes from OpenSimTerrainCompressor
//     .CreateLayerDataPacketStandardSize for fixed 16x16 matrices,
//   - WindVolumeStore outcomes (handles, error codes, counts, samples,
//     volume fields) under a fixed clock,
//   - WindVolumeConsole text for list and clear,
//   - WindValues.ReadFinite verdicts and warning lines (internal, by
//     reflection),
//   - Nini 0.9.2.16's GetBoolean/GetInt/GetFloat verdicts, and
//   - SimpleRandomWind's structural facts (internal, by reflection; its
//     Random.Shared values are not comparable across the two, so only the
//     band, the cell count, the lookup and the parameter text are recorded).
//
// It writes fixtures/wind/round.json; ordinary `cargo xtask check` does not
// run it. `cargo xtask wind verify` rebuilds and requires the same bytes.
// See README.md. The Rust replay is
// crates/ferroan-scene/src/wind_oracle_tests.rs.

using System.Buffers.Binary;
using System.Globalization;
using System.Reflection;
using System.Text;
using System.Text.Json;
using Microsoft.Extensions.Logging;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.ClientStack.LindenUDP;
using OpenSim.Region.CoreModules.World.Wind;
using OpenSim.Region.Framework.Interfaces;

static class Program
{
    static readonly string TempDir =
        Path.Combine(Path.GetTempPath(), "wind-oracle-" + Guid.NewGuid().ToString("N"));

    static readonly UUID Creator7 = UUID.Parse("00000007-0000-0000-0000-000000000000");
    static readonly UUID Creator8 = UUID.Parse("00000008-0000-0000-0000-000000000000");
    static readonly UUID Creator9 = UUID.Parse("00000009-0000-0000-0000-000000000000");
    static readonly UUID OwnerB = UUID.Parse("0000000b-0000-0000-0000-000000000000");

    sealed class PacketCase
    {
        public string Name { get; set; }
        public int Type { get; set; }
        public string[] Xs { get; set; }
        public string[] Ys { get; set; }
        public string Hex { get; set; }
    }

    sealed class Scenario
    {
        public string Name { get; set; }
        public List<string> Lines { get; set; } = new();
    }

    /// The header facts of the packet `SendWindData` sends, measured on the
    /// pinned assembly rather than read off the call site: the constructed
    /// `LayerDataPacket` carries `Reliable = true`, `SendWindData` sets only
    /// `Zerocoded`, and the flag byte `LLUDPServer.SendPacketData` tests for
    /// `MSG_RELIABLE` then reads 64.
    sealed class WindHeaderFacts
    {
        public bool Reliable { get; set; }
        public bool ZerocodedAsConstructed { get; set; }
        public bool Resent { get; set; }
        public bool AppendedAcks { get; set; }
        public int Id { get; set; }
        public string Frequency { get; set; }
        public int FlagsAfterZerocodeLine { get; set; }
        public int MsgReliable { get; set; }
        public int MsgZerocoded { get; set; }
        public int MsgResent { get; set; }
        public int MsgAppendedAcks { get; set; }
    }

    sealed class Round
    {
        public string Revision { get; set; }
        public WindHeaderFacts WindHeader { get; set; }
        public List<PacketCase> Packets { get; set; } = new();
        public List<Scenario> Store { get; set; } = new();
        public List<Scenario> Console { get; set; } = new();
        public List<Scenario> Values { get; set; } = new();
        public List<Scenario> Nini { get; set; } = new();
        public List<Scenario> Plugin { get; set; } = new();
        public List<Scenario> Param { get; set; } = new();
        public List<Scenario> Weather { get; set; } = new();
    }

    /// An <see cref="ILoggerFactory"/> that hands every category one capturing
    /// logger, so `LoggerProvider.LoggerFactory` can record the warnings the
    /// pinned module's static `DeferredLogger` writes.
    sealed class SingleLoggerFactory : ILoggerFactory
    {
        private readonly ILogger logger;

        public SingleLoggerFactory(ILogger logger) => this.logger = logger;

        public void AddProvider(ILoggerProvider provider)
        {
        }

        public ILogger CreateLogger(string categoryName) => logger;

        public void Dispose()
        {
        }
    }

    sealed class CapturingLog : ILogger
    {
        public readonly List<string> Warnings = new();

        public IDisposable BeginScope<TState>(TState state) => NullScope.Instance;

        public bool IsEnabled(LogLevel logLevel) => true;

        public void Log<TState>(
            LogLevel logLevel,
            EventId eventId,
            TState state,
            Exception exception,
            Func<TState, Exception, string> formatter)
        {
            if (logLevel == LogLevel.Warning)
            {
                Warnings.Add(formatter(state, exception));
            }
        }

        sealed class NullScope : IDisposable
        {
            public static readonly NullScope Instance = new();

            public void Dispose()
            {
            }
        }
    }

    static int Main(string[] args)
    {
        // The log-warning text formats floats with the current culture; the
        // Rust side writes dots, so record under the invariant culture.
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.DefaultThreadCurrentCulture = CultureInfo.InvariantCulture;

        var writing = false;
        var revision = "";
        var fixtures = "";
        for (var i = 0; i < args.Length; i++)
        {
            if (args[i] == "generate")
                writing = true;
            else if (args[i] == "verify")
                writing = false;
            else if (args[i] == "--revision" && i + 1 < args.Length)
                revision = args[++i];
            else if (!args[i].StartsWith("--"))
                fixtures = args[i];
        }
        if (fixtures.Length == 0 || revision.Length == 0)
        {
            Console.Error.WriteLine("usage: WindOracle generate|verify <dir> --revision <sha>");
            return 2;
        }

        var round = Build(revision);
        var json = JsonSerializer.Serialize(round, Options()) + "\n";
        var path = Path.Combine(fixtures, "round.json");
        if (writing)
        {
            Directory.CreateDirectory(fixtures);
            File.WriteAllText(path, json, new UTF8Encoding(false));
            Console.WriteLine($"wind: wrote {path}");
            return 0;
        }
        if (!File.Exists(path))
        {
            Console.Error.WriteLine("wind: missing round.json");
            return 1;
        }
        if (File.ReadAllText(path) != json)
        {
            Console.Error.WriteLine("wind: fixture does not match the pinned behavior");
            return 1;
        }
        Console.WriteLine("wind: fixture matches");
        return 0;
    }

    static JsonSerializerOptions Options() =>
        new()
        {
            WriteIndented = true,
            PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        };

    static Round Build(string revision)
    {
        var round = new Round { Revision = revision };
        round.WindHeader = HeaderFacts();
        round.Packets = PacketCases();
        round.Store = StoreScenarios();
        round.Console = ConsoleScenarios();
        round.Values = ValueScenarios();
        round.Nini = NiniScenarios();
        round.Plugin = PluginFacts();
        round.Param = ParamScenarios();
        round.Weather = WeatherScenarios();
        return round;
    }

    #region helpers

    static string Hex(ReadOnlySpan<byte> bytes) => Convert.ToHexString(bytes).ToLowerInvariant();

    static string F32(float value)
    {
        // The IEEE-754 bits, most significant byte first, so the recorded
        // text reads the way Rust's `{:08x}` on `to_bits()` writes it.
        Span<byte> bytes = stackalloc byte[4];
        BinaryPrimitives.WriteSingleBigEndian(bytes, value);
        return Hex(bytes);
    }

    static string Vec(Vector3 value) => $"{F32(value.X)},{F32(value.Y)},{F32(value.Z)}";

    static string Throw(Exception error)
    {
        var inner = error is TargetInvocationException tie && tie.InnerException != null
            ? tie.InnerException
            : error;
        return "throw:" + inner.GetType().Name;
    }

    static string WriteIni(string text)
    {
        Directory.CreateDirectory(TempDir);
        var path = Path.Combine(TempDir, Path.GetRandomFileName() + ".ini");
        File.WriteAllText(path, text, new UTF8Encoding(false));
        return path;
    }

    static WindVolumeSpec Spec(
        WindVolumeShape shape = WindVolumeShape.Sphere,
        Vector3? center = null,
        float radius = 5f,
        float height = 0f,
        float falloff = 0.5f,
        float lifetime = 10f,
        Vector3? velocity = null) =>
        new()
        {
            Shape = shape,
            Center = center ?? new Vector3(10f, 20f, 30f),
            Radius = radius,
            Height = height,
            FalloffStart = falloff,
            LifetimeSeconds = lifetime,
            Velocity = velocity ?? new Vector3(1f, 2f, 3f),
        };

    static string Volume(WindVolume v) =>
        $"volume {v.Id} creator={v.CreatorObject} owner={v.Owner} shape={v.Shape} "
        + $"center={Vec(v.Center)} radius={F32(v.Radius)} height={F32(v.Height)} "
        + $"falloff={F32(v.FalloffStart)} velocity={Vec(v.Velocity)} "
        + $"created={v.CreatedMs} expires={v.ExpiresAtMs}";

    static string Verdict(bool value) => value ? "true" : "false";

    #endregion

    #region packets

    /// The header of the packet `SendWindData` puts on the wire, measured on
    /// the pinned assembly. `CreateLayerDataPacketStandardSize`
    /// (TerrainCompressor.cs 67–69) news a `LayerDataPacket` whose generated
    /// header carries `Reliable = true` and `Zerocoded = false`;
    /// `SendWindData` (LLClientView.cs 1935–1937) sets only the zero-code bit
    /// and never clears the reliable one; `LLUDPServer.SendPacketData` then
    /// reads `MSG_RELIABLE` out of the flag byte and installs `ResendUnacked`
    /// (LLUDPServer.cs 820–821). The flag byte below is `ToBytes()[0]` after
    /// that one line: `MSG_RELIABLE | MSG_ZEROCODED` (192) for a body whose
    /// zero runs make the coded form no longer than the raw one, which is the
    /// rule `LLUDPServer.SendPacketData` applies and `build_raw` mirrors.
    static WindHeaderFacts HeaderFacts()
    {
        var xs = new float[256];
        var ys = new float[256];
        for (var i = 0; i < 256; i++)
        {
            xs[i] = i * 0.01f;
            ys[i] = -i * 0.013f;
        }

        var patches = new TerrainPatch[2]
        {
            new TerrainPatch { Data = xs },
            new TerrainPatch { Data = ys },
        };
        var packet = OpenSimTerrainCompressor.CreateLayerDataPacketStandardSize(
            patches, (byte)TerrainPatch.LayerType.Wind);

        var facts = new WindHeaderFacts
        {
            Reliable = packet.Header.Reliable,
            ZerocodedAsConstructed = packet.Header.Zerocoded,
            Resent = packet.Header.Resent,
            AppendedAcks = packet.Header.AppendedAcks,
            Id = packet.Header.ID,
            Frequency = packet.Header.Frequency.ToString(),
        };

        // SendWindData's one header line, then the byte LLUDPServer tests.
        packet.Header.Zerocoded = true;
        facts.FlagsAfterZerocodeLine = packet.ToBytes()[0];
        facts.MsgReliable = Helpers.MSG_RELIABLE;
        facts.MsgZerocoded = Helpers.MSG_ZEROCODED;
        facts.MsgResent = Helpers.MSG_RESENT;
        facts.MsgAppendedAcks = Helpers.MSG_APPENDED_ACKS;
        return facts;
    }

    static List<PacketCase> PacketCases()
    {
        var cases = new List<PacketCase>();
        foreach (var name in new[]
        {
            "zeros",
            "flat_21",
            "gradient",
            "spike",
            "negatives",
            "precision",
            "wide",
            "ramp",
            "huge_range",
        })
        {
            var xs = new float[256];
            var ys = new float[256];
            for (var i = 0; i < 256; i++)
            {
                switch (name)
                {
                    case "zeros":
                        break;
                    case "flat_21":
                        xs[i] = 21f;
                        ys[i] = 21f;
                        break;
                    case "gradient":
                        xs[i] = (i % 8) - 4f;
                        ys[i] = (i % 5) - 9f;
                        break;
                    case "spike":
                        xs[i] = i == 137 ? 100f : 0f;
                        ys[i] = i == 12 ? -70f : 0f;
                        break;
                    case "negatives":
                        xs[i] = -(i % 16) * 0.5f;
                        ys[i] = (i % 7) * 1.25f;
                        break;
                    case "precision":
                        xs[i] = i % 2 == 0 ? 1000.5f : -999.25f;
                        ys[i] = i % 3 == 0 ? 0.1f : -0.1f;
                        break;
                    case "wide":
                        xs[i] = (i % 32) - 16f;
                        ys[i] = ((i * 7) % 41) - 20f;
                        break;
                    case "ramp":
                        xs[i] = i * 0.01f;
                        ys[i] = -i * 0.013f;
                        break;
                    case "huge_range":
                        // A `[Wind] strength` past 2^31 is finite, so
                        // WindValues.ReadFinite accepts it and WindUpdate scales
                        // the band by it. PrescanPatch's
                        // `header.Range = (int)((zmax - zmin) + 1.0f)` then
                        // leaves int's range, and the pinned runtime's cast
                        // saturates there rather than answering int.MinValue:
                        // the recorded range field carries int.MaxValue's low 16
                        // bits, measured on .NET 10.0.15 linux-x64
                        // (docs/found/Q570.md). The two axes differ so the DC
                        // offset differs too.
                        xs[i] = i == 0 ? 0f : 3.0e9f;
                        ys[i] = i == 7 ? -4.0e9f : 0f;
                        break;
                }
            }

            var patches = new TerrainPatch[2]
            {
                new TerrainPatch { Data = xs },
                new TerrainPatch { Data = ys },
            };
            // SendWindData leaves X and Y at zero: the wind patch ids are 0.
            var packet = OpenSimTerrainCompressor.CreateLayerDataPacketStandardSize(
                patches, (byte)TerrainPatch.LayerType.Wind);
            cases.Add(
                new PacketCase
                {
                    Name = name,
                    Type = packet.LayerID.Type,
                    Xs = xs.Select(F32).ToArray(),
                    Ys = ys.Select(F32).ToArray(),
                    Hex = Hex(packet.LayerData.Data),
                });
        }
        return cases;
    }

    #endregion

    #region store

    static List<Scenario> StoreScenarios()
    {
        var scenarios = new List<Scenario>();

        var disabled = new Scenario { Name = "disabled" };
        {
            long now = 1000;
            var store = new WindVolumeStore(false, null, () => now);
            disabled.Lines.Add("create " + store.Create(Creator7, Creator8, Spec()));
            disabled.Lines.Add("count " + store.Count);
            disabled.Lines.Add("sample " + Vec(store.Sample(new Vector3(0f, 0f, 0f))));
            disabled.Lines.Add("list " + store.List(UUID.Zero).Count);
            disabled.Lines.Add("clear " + store.Clear());
        }
        scenarios.Add(disabled);

        var rules = new Scenario { Name = "rules" };
        {
            long now = 1000;
            // The object cap would cut the successful creates short; this
            // scenario is about the validation rules, so lift that cap only.
            var store = new WindVolumeStore(true, new WindVolumeLimits { MaxVolumesObject = 100 }, () => now);
            void Create(string name, WindVolumeSpec spec) =>
                rules.Lines.Add($"create {name} " + store.Create(Creator7, Creator8, spec));

            Create("base", Spec());
            Create("radius_zero", Spec(radius: 0f));
            Create("radius_negative", Spec(radius: -5f));
            Create("radius_nan", Spec(radius: float.NaN));
            Create("center_nan", Spec(center: new Vector3(float.NaN, 0f, 0f)));
            Create("velocity_nan", Spec(velocity: new Vector3(0f, float.NaN, 0f)));
            Create("cylinder_height_zero", Spec(WindVolumeShape.Cylinder, height: 0f));
            Create("cylinder_height_negative", Spec(WindVolumeShape.Cylinder, height: -3f));
            Create("cylinder_height_nan", Spec(WindVolumeShape.Cylinder, height: float.NaN));
            Create("falloff_negative", Spec(falloff: -0.1f));
            Create("falloff_over", Spec(falloff: 1.5f));
            Create("falloff_nan", Spec(falloff: float.NaN));
            Create("lifetime_zero", Spec(lifetime: 0f));
            Create("lifetime_negative", Spec(lifetime: -1f));
            Create("lifetime_nan", Spec(lifetime: float.NaN));
            Create("radius_over", Spec(radius: 129f));
            Create("cylinder_height_over", Spec(WindVolumeShape.Cylinder, height: 513f));
            Create("lifetime_over", Spec(lifetime: 3601f));
            Create("speed_over", Spec(velocity: new Vector3(51f, 0f, 0f)));
            // The caps are `>`, so the boundary values are accepted.
            Create("radius_boundary", Spec(radius: 128f));
            Create("cylinder_height_boundary", Spec(WindVolumeShape.Cylinder, height: 512f));
            Create("speed_boundary", Spec(velocity: new Vector3(30f, 40f, 0f)));
            // The rules come before the caps, and the caps in this order.
            Create("radius_and_lifetime_over", Spec(radius: 129f, lifetime: 3601f));
            Create("lifetime_and_speed_over", Spec(lifetime: 3601f, velocity: new Vector3(51f, 0f, 0f)));
            rules.Lines.Add("count " + store.Count);
            // The lifetime product is a float multiply, then the cast. The
            // fractional volumes are listed too, so their expiry times are
            // recorded: 2.675 seconds must expire 2675 ms out, which an f64
            // product would truncate to 2674.
            Create("fractional", Spec(lifetime: 2.675f));
            Create("fractional_small", Spec(lifetime: 0.1f));
            foreach (var v in store.List(UUID.Zero))
            {
                rules.Lines.Add(Volume(v));
            }
        }
        scenarios.Add(rules);

        var caps = new Scenario { Name = "caps" };
        {
            long now = 1000;
            var store = new WindVolumeStore(true, null, () => now);
            for (var i = 0; i < 4; i++)
            {
                caps.Lines.Add("create A" + i + " " + store.Create(Creator7, Creator8, Spec()));
            }
            caps.Lines.Add("create A4 " + store.Create(Creator7, Creator8, Spec()));
            // A nil creator skips the object cap.
            for (var i = 0; i < 6; i++)
            {
                caps.Lines.Add("create nil" + i + " " + store.Create(UUID.Zero, Creator8, Spec()));
            }
            for (var i = 0; i < 4; i++)
            {
                caps.Lines.Add("create B" + i + " " + store.Create(Creator9, Creator8, Spec()));
            }
            caps.Lines.Add("create B4 " + store.Create(Creator9, Creator8, Spec()));
            caps.Lines.Add("create C " + store.Create(Creator9, Creator7, Spec()));
            caps.Lines.Add("create D " + store.Create(Creator8, Creator7, Spec()));
            caps.Lines.Add("create E " + store.Create(OwnerB, Creator7, Spec()));
            caps.Lines.Add("create F " + store.Create(UUID.Parse("0000000c-0000-0000-0000-000000000000"), Creator7, Spec()));
            caps.Lines.Add("create G " + store.Create(UUID.Parse("0000000d-0000-0000-0000-000000000000"), Creator7, Spec()));
            caps.Lines.Add("count " + store.Count);
        }
        scenarios.Add(caps);

        var remove = new Scenario { Name = "remove" };
        {
            long now = 1000;
            var store = new WindVolumeStore(true, null, () => now);
            store.Create(Creator7, Creator8, Spec());
            store.Create(Creator7, Creator8, Spec());
            store.Create(Creator9, Creator8, Spec());
            remove.Lines.Add("remove 1 nil " + store.Remove(1, UUID.Zero));
            remove.Lines.Add("remove 1 again " + store.Remove(1, UUID.Zero));
            remove.Lines.Add("remove 2 wrong " + store.Remove(2, Creator9));
            remove.Lines.Add("remove 2 right " + store.Remove(2, Creator7));
            remove.Lines.Add("remove_by_creator A " + store.RemoveByCreator(Creator7));
            remove.Lines.Add("create after " + store.Create(Creator9, Creator8, Spec()));
            remove.Lines.Add("remove_by_creator B " + store.RemoveByCreator(Creator9));
            remove.Lines.Add("create A " + store.Create(Creator7, Creator8, Spec()));
            remove.Lines.Add("create A again " + store.Create(Creator7, Creator8, Spec()));
            remove.Lines.Add("clear " + store.Clear());
            remove.Lines.Add("count " + store.Count);
            remove.Lines.Add("create after clear " + store.Create(Creator7, Creator8, Spec()));
        }
        scenarios.Add(remove);

        var expiry = new Scenario { Name = "expiry" };
        {
            long now = 1000;
            var store = new WindVolumeStore(true, null, () => now);
            store.Create(Creator7, Creator8, Spec(lifetime: 10f));
            expiry.Lines.Add("count alive " + store.Count);
            now += 9_999;
            expiry.Lines.Add("count 9999 " + store.Count);
            expiry.Lines.Add("sample 9999 " + Vec(store.Sample(new Vector3(10f, 20f, 30f))));
            now += 1;
            expiry.Lines.Add("count 10000 " + store.Count);
            expiry.Lines.Add("sample expired " + Vec(store.Sample(new Vector3(10f, 20f, 30f))));
            expiry.Lines.Add("list expired " + store.List(UUID.Zero).Count);
            now += 1_000;
            store.PruneExpired();
            expiry.Lines.Add("count pruned " + store.Count);
            expiry.Lines.Add("create after prune " + store.Create(Creator7, Creator8, Spec(lifetime: 60f)));
            now += 60_000;
            expiry.Lines.Add("count second expired " + store.Count);
            store.PruneExpired();
            expiry.Lines.Add("count second pruned " + store.Count);
            expiry.Lines.Add("create after second " + store.Create(Creator7, Creator8, Spec(lifetime: 60f)));
        }
        scenarios.Add(expiry);

        var sample = new Scenario { Name = "sample" };
        {
            long now = 1000;
            var store = new WindVolumeStore(true, null, () => now);
            store.Create(
                Creator7,
                Creator8,
                Spec(center: new Vector3(0f, 0f, 0f), radius: 10f, falloff: 0.5f,
                    lifetime: 60f, velocity: new Vector3(1f, 2f, 3f)));
            sample.Lines.Add("center " + Vec(store.Sample(new Vector3(0f, 0f, 0f))));
            sample.Lines.Add("falloff_start " + Vec(store.Sample(new Vector3(5f, 0f, 0f))));
            sample.Lines.Add("inside_falloff " + Vec(store.Sample(new Vector3(6f, 0f, 0f))));
            sample.Lines.Add("edge " + Vec(store.Sample(new Vector3(10f, 0f, 0f))));
            sample.Lines.Add("outside " + Vec(store.Sample(new Vector3(10.5f, 0f, 0f))));
            sample.Lines.Add("below " + Vec(store.Sample(new Vector3(0f, 0f, -20f))));
            sample.Lines.Add("nan_point " + Vec(store.Sample(new Vector3(float.NaN, 0f, 0f))));
            // Two volumes at one point: the sum clamps to the speed cap.
            store.Create(
                Creator9,
                Creator8,
                Spec(center: new Vector3(0f, 0f, 0f), radius: 10f, falloff: 0.5f,
                    lifetime: 60f, velocity: new Vector3(30f, 40f, 0f)));
            sample.Lines.Add("clamped_sum " + Vec(store.Sample(new Vector3(0f, 0f, 0f))));
            sample.Lines.Add("clamped_falloff " + Vec(store.Sample(new Vector3(6f, 0f, 0f))));
        }
        scenarios.Add(sample);

        var cylinder = new Scenario { Name = "cylinder" };
        {
            long now = 1000;
            var store = new WindVolumeStore(true, null, () => now);
            store.Create(
                Creator7,
                Creator8,
                Spec(WindVolumeShape.Cylinder, center: new Vector3(0f, 0f, 0f),
                    radius: 4f, height: 20f, falloff: 0.5f, lifetime: 60f,
                    velocity: new Vector3(0f, 5f, 0f)));
            cylinder.Lines.Add("center " + Vec(store.Sample(new Vector3(0f, 0f, 0f))));
            cylinder.Lines.Add("horizontal_falloff " + Vec(store.Sample(new Vector3(3f, 0f, 0f))));
            cylinder.Lines.Add("horizontal_edge " + Vec(store.Sample(new Vector3(4f, 0f, 0f))));
            cylinder.Lines.Add("horizontal_outside " + Vec(store.Sample(new Vector3(4.5f, 0f, 0f))));
            // The cylinder stands on Z: a Y displacement leaves its radius.
            cylinder.Lines.Add("y_is_horizontal " + Vec(store.Sample(new Vector3(0f, 7f, 0f))));
            cylinder.Lines.Add("vertical_inside " + Vec(store.Sample(new Vector3(0f, 0f, 7f))));
            cylinder.Lines.Add("vertical_falloff " + Vec(store.Sample(new Vector3(0f, 0f, 9f))));
            cylinder.Lines.Add("vertical_edge " + Vec(store.Sample(new Vector3(0f, 0f, 10f))));
            cylinder.Lines.Add("vertical_outside " + Vec(store.Sample(new Vector3(0f, 0f, 10.5f))));
            cylinder.Lines.Add("height_ignored_for_sphere");
        }
        scenarios.Add(cylinder);

        var limits = new Scenario { Name = "limits" };
        {
            long now = 1000;
            var tight = new WindVolumeLimits
            {
                MaxVolumesRegion = 2,
                MaxVolumesObject = 1,
                MaxRadius = 10f,
                MaxHeight = 20f,
                MaxSpeed = 5f,
                MaxLifetimeSeconds = 60f,
            };
            var store = new WindVolumeStore(true, tight, () => now);
            limits.Lines.Add("create one " + store.Create(Creator7, Creator8, Spec(radius: 10f, lifetime: 60f, velocity: new Vector3(3f, 4f, 0f))));
            limits.Lines.Add("create two " + store.Create(Creator9, Creator8, Spec(radius: 10f, lifetime: 60f, velocity: new Vector3(3f, 4f, 0f))));
            limits.Lines.Add("create third " + store.Create(OwnerB, Creator8, Spec(radius: 10f, lifetime: 60f, velocity: new Vector3(3f, 4f, 0f))));
            // The rules are checked before the caps, so these answer with the
            // rule code even though the region is full.
            limits.Lines.Add("create radius over " + store.Create(Creator7, Creator8, Spec(radius: 10.5f)));
            limits.Lines.Add("create height over " + store.Create(Creator7, Creator8, Spec(WindVolumeShape.Cylinder, height: 21f)));
            limits.Lines.Add("create speed over " + store.Create(Creator7, Creator8, Spec(velocity: new Vector3(5.5f, 0f, 0f))));
            limits.Lines.Add("create lifetime over " + store.Create(Creator7, Creator8, Spec(lifetime: 61f)));
            // A zero speed cap accepts a zero velocity and zeroes any sum.
            var zeroed = new WindVolumeStore(
                true,
                new WindVolumeLimits { MaxSpeed = 0f },
                () => now);
            zeroed.Create(Creator7, Creator8, Spec(velocity: new Vector3(0f, 0f, 0f)));
            limits.Lines.Add("zero_cap_sample " + Vec(zeroed.Sample(new Vector3(10f, 20f, 30f))));
        }
        scenarios.Add(limits);

        return scenarios;
    }

    #endregion

    #region console

    static List<Scenario> ConsoleScenarios()
    {
        var scenarios = new List<Scenario>();

        var off = new Scenario { Name = "off" };
        {
            long now = 1000;
            var store = new WindVolumeStore(false, null, () => now);
            var lines = new List<string>();
            WindVolumeConsole.List(store, "Test Region", now, line => lines.Add(line));
            var removed = WindVolumeConsole.Clear(store, "Test Region", Array.Empty<string>(), line => lines.Add(line));
            off.Lines.Add("removed " + removed);
            foreach (var line in lines)
            {
                off.Lines.Add("line|" + line);
            }
        }
        scenarios.Add(off);

        var listing = new Scenario { Name = "list" };
        {
            long now = 1000;
            var store = new WindVolumeStore(true, null, () => now);
            store.Create(Creator7, Creator8, Spec());
            store.Create(
                Creator7,
                Creator8,
                Spec(WindVolumeShape.Cylinder, radius: 5f, height: 40f,
                    velocity: new Vector3(1.25f, 0f, -2.5f)));
            var lines = new List<string>();
            void Emit() => WindVolumeConsole.List(store, "Test Region", now, line => lines.Add(line));
            Emit();
            now = 6_000;
            Emit();
            now = 12_000;
            Emit();
            store.PruneExpired();
            Emit();
            // The cap line reads the store's own limits.
            var limited = new WindVolumeStore(
                true,
                new WindVolumeLimits { MaxVolumesRegion = 2 },
                () => now);
            limited.Create(Creator7, Creator8, Spec());
            var limitedLines = new List<string>();
            WindVolumeConsole.List(limited, "R", now, line => limitedLines.Add(line));
            listing.Lines.Add("empty");
            listing.Lines.Add("count 0");
            foreach (var line in lines)
            {
                listing.Lines.Add("line|" + line);
            }
            foreach (var line in limitedLines)
            {
                listing.Lines.Add("limited|" + line);
            }
            // An empty region lists the header only.
            var empty = new WindVolumeStore(true, null, () => now);
            var emptyLines = new List<string>();
            WindVolumeConsole.List(empty, "Empty", now, line => emptyLines.Add(line));
            foreach (var line in emptyLines)
            {
                listing.Lines.Add("empty|" + line);
            }
        }
        scenarios.Add(listing);

        var rounding = new Scenario { Name = "rounding" };
        {
            long now = 1000;
            var store = new WindVolumeStore(true, null, () => now);
            // The first volume's values are the exact binary midpoints of the
            // two-decimal format (k/8): 1.125, 0.125, 2.625, 0.625, 3.625 and
            // -0.625 all sit halfway between two results, so the recorded text
            // pins the rounding mode and not only the digit count.
            rounding.Lines.Add(
                "create midpoint "
                    + store.Create(
                        Creator7,
                        Creator8,
                        Spec(
                            WindVolumeShape.Cylinder,
                            center: new Vector3(1.125f, 0.125f, 2.625f),
                            radius: 0.625f,
                            height: 3.625f,
                            velocity: new Vector3(0.125f, -0.625f, 1.125f))));
            // The next two are the values a rounding of the float's exact
            // binary value gets wrong. 1.135f is 1.1349999904632568359375, and
            // 2.675f and 0.615f sit below their midpoints too, but a custom
            // pattern rounds the seven-significant-digit spelling
            // (SinglePrecisionCustomFormat), which spells all three at their
            // midpoint, so the pin prints 1.14, 2.68 and 0.62 where a rounding
            // of the exact value prints 1.13, 2.67 and 0.61. The third
            // volume's centre is past seven significant digits: the spelling
            // cannot carry them, so 100000.13f prints "100000.1" and
            // 1234567.9f prints "1234568", and -1.135f prints "-1.14". The
            // centre is the one field Validate leaves unbounded
            // (WindVolumeStore.cs 177), which is where these values live.
            rounding.Lines.Add(
                "create seven digits "
                    + store.Create(
                        Creator7,
                        Creator8,
                        Spec(
                            WindVolumeShape.Cylinder,
                            center: new Vector3(1.135f, 2.675f, 0.615f),
                            radius: 0.625f,
                            height: 3.625f)));
            rounding.Lines.Add(
                "create wide "
                    + store.Create(
                        Creator7,
                        Creator8,
                        Spec(
                            WindVolumeShape.Cylinder,
                            center: new Vector3(100000.13f, 1234567.9f, -1.135f),
                            radius: 0.625f,
                            height: 3.625f)));
            var lines = new List<string>();
            WindVolumeConsole.List(store, "Test Region", now, line => lines.Add(line));
            foreach (var line in lines)
            {
                rounding.Lines.Add("line|" + line);
            }
        }
        scenarios.Add(rounding);

        var clearing = new Scenario { Name = "clear" };
        {
            long now = 1000;
            var store = new WindVolumeStore(true, null, () => now);
            store.Create(Creator7, Creator8, Spec());
            store.Create(Creator7, Creator8, Spec());
            store.Create(Creator9, Creator8, Spec());

            void Clear(string name, params string[] args)
            {
                var lines = new List<string>();
                var removed = WindVolumeConsole.Clear(store, "R", args, line => lines.Add(line));
                clearing.Lines.Add($"clear {name} removed {removed}");
                foreach (var line in lines)
                {
                    clearing.Lines.Add("line|" + line);
                }
            }

            Clear("all");
            Clear("word-all", "all");
            Clear("word-ALL", "ALL");
            store.Create(Creator7, Creator8, Spec());
            store.Create(Creator9, Creator8, Spec());
            Clear("junk", "5x");
            Clear("missing", "9");
            Clear("zero", "0");
            Clear("negative", "-1");
            Clear("handle", "4");
            store.Create(Creator7, Creator8, Spec());
            Clear("object-A", "object", Creator7.ToString());
            Clear("object-B", "object", Creator9.ToString());
            Clear("object-nil", "object", UUID.Zero.ToString());
            Clear("object-junk", "object", "nope");
            Clear("object-alone", "object");
            Clear("left", "5");
        }
        scenarios.Add(clearing);

        return scenarios;
    }

    #endregion

    #region values

    static List<Scenario> ValueScenarios()
    {
        var values = typeof(WindVolumeStore).Assembly.GetType(
            "OpenSim.Region.CoreModules.World.Wind.WindValues");
        var readFinite = values.GetMethod("ReadFinite", BindingFlags.Public | BindingFlags.Static);
        var scenarios = new List<Scenario>();
        var scenario = new Scenario { Name = "read_finite" };
        var cases = new (string Name, string Ini, string Key, float Default)[]
        {
            ("missing", "[Wind]\n", "strength", 1f),
            ("finite", "[Wind]\nstrength = 2.5\n", "strength", 1f),
            ("nan", "[Wind]\nstrength = NaN\n", "strength", 1f),
            ("infinity", "[Wind]\nstrength = Infinity\n", "strength", 1f),
            ("overflow", "[Wind]\nstrength = 1e40\n", "strength", 1f),
            ("abbrev", "[Wind]\nstrength = inf\n", "strength", 1f),
            ("junk", "[Wind]\nstrength = abc\n", "strength", 1f),
            ("thousands", "[Wind]\nstrength = 1,0\n", "strength", 1f),
            ("other_default", "[Wind]\nstrength = NaN\n", "strength", 2.5f),
        };
        foreach (var (name, ini, key, default_value) in cases)
        {
            var source = new IniConfigSource(WriteIni(ini));
            var config = source.Configs["Wind"];
            var log = new CapturingLog();
            try
            {
                var result = readFinite.Invoke(null, new object[] { config, "SimpleRandomWind", key, default_value, log });
                scenario.Lines.Add($"readfinite {name} {F32((float)result)} {log.Warnings.Count}");
                foreach (var warning in log.Warnings)
                {
                    scenario.Lines.Add("warning|" + warning);
                }
            }
            catch (Exception error)
            {
                scenario.Lines.Add($"readfinite {name} {Throw(error)} {log.Warnings.Count}");
            }
        }
        scenarios.Add(scenario);
        return scenarios;
    }

    #endregion

    #region nini

    static List<Scenario> NiniScenarios()
    {
        var texts = new (string Kind, string[] Values)[]
        {
            (
                "bool",
                new[]
                {
                    "true", "false", "TRUE", "False", "t", " true ", "true x", "", "yes", "1", "0", "True ",
                }
            ),
            (
                "int",
                new[]
                {
                    "7", " 200 ", "abc", "99999999999", "-3", "7.5", "0x10", "1,0", "2147483648", "2147483647", "+5",
                    // Rust's integer `parse` rejects a digit separator, as .NET's
                    // does: the underscore is a literal-only spelling here.
                    "1_0", "1_000", "_7", "7_",
                }
            ),
            (
                "float",
                new[]
                {
                    "1.5", "NaN", "nan", "Infinity", "-Infinity", "inf", "1e40", ".5", "5.", "1,0", "abc", "", "0.1",
                    "1_0.5", "1_0e1",
                }
            ),
        };

        var builder = new StringBuilder("[Wind]\n");
        var rows = new List<(string Key, string Kind)>();
        var index = 0;
        foreach (var (kind, values) in texts)
        {
            foreach (var value in values)
            {
                var key = $"k{index:00}";
                builder.Append(key).Append(" = ").Append(value).Append('\n');
                rows.Add((key, kind));
                index++;
            }
        }
        var source = new IniConfigSource(WriteIni(builder.ToString()));
        var config = source.Configs["Wind"];
        var scenario = new Scenario { Name = "getters" };
        foreach (var (key, _) in rows)
        {
            scenario.Lines.Add($"nini {key} {GetBool(config, key)} {GetInt(config, key)} {GetFloat(config, key)}");
        }
        scenario.Lines.Add(
            $"nini missing {GetBool(config, "no_such_key")} {GetInt(config, "no_such_key")} {GetFloat(config, "no_such_key")}");
        var scenarios = new List<Scenario> { scenario };
        return scenarios;
    }

    static string GetBool(IConfig config, string key)
    {
        try
        {
            return "bool=" + Verdict(config.GetBoolean(key, false));
        }
        catch (Exception error)
        {
            return "bool=" + Throw(error);
        }
    }

    static string GetInt(IConfig config, string key)
    {
        try
        {
            return "int=" + config.GetInt(key, 150);
        }
        catch (Exception error)
        {
            return "int=" + Throw(error);
        }
    }

    static string GetFloat(IConfig config, string key)
    {
        try
        {
            return "float=" + F32(config.GetFloat(key, 1f));
        }
        catch (Exception error)
        {
            return "float=" + Throw(error);
        }
    }

    #endregion

    #region plugin

    static List<Scenario> PluginFacts()
    {
        var scenario = new Scenario { Name = "simple_random_wind" };
        var type = typeof(WindVolumeStore).Assembly.GetType(
            "OpenSim.Region.CoreModules.World.Wind.Plugins.SimpleRandomWind");
        var created = Activator.CreateInstance(type, nonPublic: true);
        var plugin = (IWindModelPlugin)created;
        var identity = (IPlugin)created;

        scenario.Lines.Add("name " + identity.Name);
        scenario.Lines.Add("version " + identity.Version);
        scenario.Lines.Add("description " + plugin.Description);
        foreach (var pair in plugin.WindParams().OrderBy(pair => pair.Key, StringComparer.Ordinal))
        {
            scenario.Lines.Add($"param {pair.Key} {pair.Value}");
        }

        var changed = plugin.WindUpdate(0);
        scenario.Lines.Add("update " + Verdict(changed));
        var cells = plugin.WindLLClientArray();
        scenario.Lines.Add("cells " + cells.Length);
        Band(scenario, cells, 1.0f);

        // The cell lookup floors and clamps, and reads the same array.
        var consistent =
            Same(cells[16], plugin.WindSpeed(8f, 24f, 999f))
            && Same(cells[0], plugin.WindSpeed(-100f, -100f, 0f))
            && Same(cells[255], plugin.WindSpeed(256f, 256f, 0f))
            && Same(cells[0], plugin.WindSpeed(0f, 0f, -7f));
        scenario.Lines.Add("lookup_consistent " + Verdict(consistent));

        // A position past int's range. The C# `(int)` cast at
        // SimpleRandomWind.cs 108-109 saturates on this runtime, so the lookup
        // lands on the clamped far edge; a MinValue answer would put it on the
        // near one. A NaN casts to 0 and lands on the first cell.
        var absurd =
            Same(cells[255], plugin.WindSpeed(1e30f, 1e30f, 0f))
            && Same(cells[255], plugin.WindSpeed(float.MaxValue, float.MaxValue, 0f))
            && Same(cells[0], plugin.WindSpeed(-1e30f, -1e30f, 0f))
            && Same(cells[0], plugin.WindSpeed(float.NaN, float.NaN, 0f));
        scenario.Lines.Add("lookup_absurd " + Verdict(absurd));

        plugin.WindParamSet("strength", 2.5f);
        scenario.Lines.Add("strength " + F32(plugin.WindParamGet("strength")));
        plugin.WindUpdate(1);
        Band(scenario, plugin.WindLLClientArray(), 2.5f);
        plugin.WindParamSet("nope", 5f);
        scenario.Lines.Add("strength_after_unknown_set " + F32(plugin.WindParamGet("strength")));
        try
        {
            plugin.WindParamGet("nope");
            scenario.Lines.Add("paramget_unknown none");
        }
        catch (Exception error)
        {
            scenario.Lines.Add($"paramget_unknown {error.GetType().Name}|{error.Message}");
        }

        // WindConfig reads the strength key of the section config. The
        // non-finite case falls back to the plugin's own default of 1.0
        // (the warning goes to the plugin's logger, which is not injectable).
        var config = new IniConfigSource(WriteIni("[Wind]\nstrength = 0.5\n")).Configs["Wind"];
        plugin.WindConfig(null, config);
        scenario.Lines.Add("strength_config " + F32(plugin.WindParamGet("strength")));
        var nan = new IniConfigSource(WriteIni("[Wind]\nstrength = NaN\n")).Configs["Wind"];
        plugin.WindConfig(null, nan);
        scenario.Lines.Add("strength_nan_config " + F32(plugin.WindParamGet("strength")));
        // A null section config leaves the strength as it is.
        plugin.WindConfig(null, null);
        scenario.Lines.Add("strength_null_config " + F32(plugin.WindParamGet("strength")));

        var scenarios = new List<Scenario> { scenario };
        return scenarios;
    }

    static bool Same(Vector2 cell, Vector3 wind) =>
        cell.X == wind.X && cell.Y == wind.Y && wind.Z == 0f;

    static void Band(Scenario scenario, Vector2[] cells, float strength)
    {
        var ok = cells.Length == 256;
        foreach (var cell in cells)
        {
            ok &= cell.X >= -strength && cell.X < strength;
            ok &= cell.Y >= -strength && cell.Y < strength;
        }
        scenario.Lines.Add($"band {F32(strength)} {Verdict(ok)}");
    }

    #endregion

    #region module param

    /// <summary>
    /// Three scenarios about the module's own paths. `wind_param_set` is
    /// `WindModule.WindParamSet` (WindModule.cs 600-618): the module refuses a
    /// non-finite value with its own warning and leaves the stored value
    /// unchanged, above the plugin's `WindParamSet` (SimpleRandomWind.cs
    /// 147-155), which stores whatever it is handed. The console path cannot
    /// reach the gate (`float.TryParse` plus `IsFinite` answer first,
    /// WindModule.cs 379-383), so the scenario calls the method directly, as
    /// `OSSL_Api.cs` 1706 does. `console_grammar` measures the two conditions
    /// that gate is reached through, over the text matrix below, and
    /// `initialise_rate` records the one warning the module writes on its own
    /// at region start, `Initialise`'s below-1 rate gate (79-88), whose console
    /// twin `SetUpdateRate` answers with different text (353).
    /// </summary>
    static List<Scenario> ParamScenarios()
    {
        var scenario = new Scenario { Name = "wind_param_set" };
        var type = typeof(WindVolumeStore).Assembly.GetType(
            "OpenSim.Region.CoreModules.World.Wind.Plugins.SimpleRandomWind");
        var created = Activator.CreateInstance(type, nonPublic: true);
        var plugin = (IWindModelPlugin)created;
        var plugin_name = ((IPlugin)created).Name;

        var module = new WindModule();
        var registry = (System.Collections.IDictionary)typeof(WindModule)
            .GetField("m_availableWindPlugins", BindingFlags.NonPublic | BindingFlags.Instance)!
            .GetValue(module)!;
        registry[plugin_name] = plugin;

        var log = new CapturingLog();
        var previous = LoggerProvider.LoggerFactory;
        LoggerProvider.LoggerFactory = new SingleLoggerFactory(log);
        try
        {
            module.WindParamSet(plugin_name, "strength", 2.5f);
            Warned(scenario, log, $"set finite {F32(plugin.WindParamGet("strength"))}");

            // The non-finite words are labels, not bits: .NET's `float.NaN`
            // and Rust's `f32::NAN` differ in the sign bit, and the fixture
            // normalises a recorded NaN anyway (docs/found/Q570.md).
            foreach (var (name, value) in new[]
                     {
                         ("nan", float.NaN),
                         ("positive_infinity", float.PositiveInfinity),
                         ("negative_infinity", float.NegativeInfinity),
                     })
            {
                module.WindParamSet(plugin_name, "strength", value);
                Warned(scenario, log, $"set {name} {F32(plugin.WindParamGet("strength"))}");
            }

            // A finite value still stores after the refusals.
            module.WindParamSet(plugin_name, "strength", 7.5f);
            Warned(scenario, log, $"set finite_again {F32(plugin.WindParamGet("strength"))}");

            try
            {
                module.WindParamSet("NoSuchWind", "strength", 1f);
                scenario.Lines.Add("set unknown none");
            }
            catch (Exception error)
            {
                scenario.Lines.Add($"set unknown {Throw(error)}|{error.Message}");
            }

            // The console rate setter parses with `int.TryParse`
            // (WindModule.cs 349), the grammar Nini's `GetInt` uses and the one
            // the `nini` section records refusing `1_0` and `1_000`. The three
            // lines keep their order: the refusal, an accepted rate, and the
            // below-1 text, which names the rate the accepted line installed.
            scenario.Lines.Add("rate 1_000 |" + module.SetUpdateRate("1_000"));
            scenario.Lines.Add("rate 7 |" + module.SetUpdateRate("7"));
            scenario.Lines.Add("rate 0 |" + module.SetUpdateRate("0"));
        }
        finally
        {
            LoggerProvider.LoggerFactory = previous;
        }

        return new List<Scenario> { scenario, ConsoleGrammar(), InitialiseRate() };
    }

    /// <summary>
    /// A private field's value as text. The fixture's lines name the field's
    /// value, so a field the pin renames must throw here rather than record an
    /// empty string that reads like a verdict.
    /// </summary>
    static string Private(WindModule module, string name)
    {
        var field = typeof(WindModule).GetField(name, BindingFlags.NonPublic | BindingFlags.Instance);
        if (field == null)
        {
            throw new InvalidOperationException("WindModule has no field " + name);
        }

        var value = field.GetValue(module);
        return value is bool flag ? (flag ? "true" : "false") : Convert.ToString(value, CultureInfo.InvariantCulture);
    }

    /// <summary>
    /// `WindModule.Initialise`'s rate gate (WindModule.cs 79-88). Nini's `GetInt`
    /// reads the key with the default 150, a value below 1 takes that default
    /// with the module's own warning, and the warning names the value it read and
    /// the default it fell back to. The console's `SetUpdateRate` answers
    /// different text for the same below-1 value (353), which the
    /// `wind_param_set` scenario records; this is the other path, the one a
    /// region start reaches, and nothing covered it. `enabled` and the rate are
    /// the module's private fields, and both are recorded so the
    /// no-`[Wind]`-section case shows what the pin leaves them at: `m_enabled`
    /// starts false (54), and the gate never runs when `Configs["Wind"]` is null
    /// (75). Plugin discovery is cheap here — `PluginDiscoveryFactory.Create`
    /// only constructs a discovery object (IPluginDiscovery.cs 56-60), whose
    /// scanning happens in `AddRegion`, which this does not call.
    /// </summary>
    static Scenario InitialiseRate()
    {
        var scenario = new Scenario { Name = "initialise_rate" };
        var cases = new (string Name, string Ini)[]
        {
            ("zero", "[Wind]\nwind_update_rate = 0\n"),
            ("negative", "[Wind]\nwind_update_rate = -5\n"),
            ("one", "[Wind]\nwind_update_rate = 1\n"),
            ("key_absent", "[Wind]\n"),
            ("no_section", ""),
        };
        var log = new CapturingLog();
        var previous = LoggerProvider.LoggerFactory;
        LoggerProvider.LoggerFactory = new SingleLoggerFactory(log);
        try
        {
            foreach (var (name, ini) in cases)
            {
                var module = new WindModule();
                module.Initialise(new IniConfigSource(WriteIni(ini)));
                Warned(
                    scenario,
                    log,
                    $"initialise {name} enabled={Private(module, "m_enabled")} rate={Private(module, "m_frameUpdateRate")}");
            }
        }
        finally
        {
            LoggerProvider.LoggerFactory = previous;
        }

        return scenario;
    }

    /// <summary>
    /// The grammar of the console parameter value. `HandleConsoleParamCommand`
    /// (WindModule.cs 379) calls the single-argument `float.TryParse` and then
    /// `float.IsFinite`, and the single-argument overload is
    /// `NumberStyles.Float | NumberStyles.AllowThousands` under
    /// `CultureInfo.CurrentCulture`, so a value whose group separator is the
    /// culture's reads as one number. Measured on .NET 10.0.15 linux-x64:
    /// invariant's group separator is "," and its decimal is ".", so "1,024"
    /// reads as 1024, "12,34,567" as 1234567 and "1,024.5" as 1024.5, while
    /// `NumberStyles.Float` alone — the style `ReadNumber` uses (477) — refuses
    /// all three. The same text reads differently under another culture: de-DE
    /// and fr-FR take "1,024" as 1.024, and fr-FR takes "1 024" as 1024. This
    /// process fixes the culture to invariant (Program.cs 151-152), so the
    /// recorded verdicts are the invariant ones, and the record in
    /// `docs/found/Q570.md` names the culture as part of the divergence.
    /// "inf" is refused here and "Infinity" parses to a non-finite value, which
    /// the finite check then refuses: the handler answers "Invalid value" for
    /// both, as it does for a text that does not parse at all.
    /// </summary>
    static Scenario ConsoleGrammar()
    {
        var scenario = new Scenario { Name = "console_grammar" };
        foreach (var text in ConsoleGrammarTexts)
        {
            scenario.Lines.Add($"grammar \"{text}\" |{ConsoleValueVerdict(text)}");
        }

        return scenario;
    }

    /// The matrix `ConsoleGrammar` walks, in order. The replay carries the same
    /// list, so a text added here has to be answered on the Rust side too.
    static readonly string[] ConsoleGrammarTexts =
    {
        "1,024",
        "1,0",
        "12,34,567",
        "1,024.5",
        "1_000",
        "7",
        " 7 ",
        "1e1",
        "1.5",
        ".5",
        "5.",
        "+7",
        "NaN",
        "nan",
        "Infinity",
        "-Infinity",
        "inf",
        "abc",
        "",
        "0x10",
        "1 024",
        "1;024",

        // The trim set. `NumberStyles`' leading and trailing white is U+0009
        // through U+000D and U+0020 and nothing else, measured on .NET
        // 10.0.15 linux-x64 over all 25 code points of the Unicode
        // `White_Space` property: a non-breaking space (U+00A0), a figure
        // space (U+2007) and an en quad (U+2000) are refused by both
        // `int.TryParse` and `float.TryParse`, leading and trailing alike,
        // while `Char.IsWhiteSpace` — the property Rust's `str::trim` uses —
        // accepts every one of them. These three are the ones the Rust replay
        // repeats: a non-breaking space at each end and a figure space at the
        // front. Written as escapes, because the recorded line has to stay
        // printable and both sides have to name the same code points.
        "\u00a07",
        "7\u00a0",
        "\u20077",
    };

    /// What the handler does with the text: the parse, then the finite check,
    /// then the bits it would store.
    static string ConsoleValueVerdict(string text)
    {
        if (!float.TryParse(text, out float value))
            return "refused";
        if (!float.IsFinite(value))
            return "not_finite";
        return "set " + F32(value);
    }

    /// One line plus however many warnings the call wrote, then a cleared log.
    static void Warned(Scenario scenario, CapturingLog log, string line)
    {
        scenario.Lines.Add($"{line} warnings {log.Warnings.Count}");
        foreach (var warning in log.Warnings)
        {
            scenario.Lines.Add("warning|" + warning);
        }

        log.Warnings.Clear();
    }

    #endregion

    #region weather

    /// <summary>
    /// `WindModule.CreateWindVolumes`'s `[Weather]` reads (WindModule.cs
    /// 424-482). `ReadCount` parses with `NumberStyles.Integer` and
    /// `ReadNumber` with `NumberStyles.Float`, both invariant, so text neither
    /// accepts takes the key's default with a warning. The underscore keys are
    /// the digit separators this record's Nini section also carries: the pin
    /// refuses them and so does Rust's `parse`, which is what the replay
    /// compares. `enabled = true` keeps the store live, so a default that the
    /// read never reached would still show as the default.
    /// </summary>
    static List<Scenario> WeatherScenarios()
    {
        return new List<Scenario>
        {
            WeatherReads(
                "limits",
                new[]
                {
                    "[Weather]",
                    "enabled = true",
                    "max_volumes_region = 1_0",
                    "max_volumes_object = 9",
                    "max_radius = 1_0.5",
                    "max_height = 64",
                    "max_speed = 1_0e1",
                    "max_lifetime = 120",
                },
                "weather reads done"
            ),

            // `ReadNumber`'s second condition, `float.IsFinite`
            // (WindModule.cs 477), refuses NaN and both infinities with the
            // warning of a text it cannot parse, because a cap that is not a
            // finite number would make every comparison with it false and so
            // would cap nothing. Every value in `limits` parses, so that
            // scenario cannot reach this branch; the two count keys here stay
            // finite and parse, so each warning below is the float reader's.
            // The four spellings are the ones .NET's `float.TryParse` accepts
            // as non-finite, lower case included, and both signs of infinity.
            WeatherReads(
                "limits_non_finite",
                new[]
                {
                    "[Weather]",
                    "enabled = true",
                    "max_volumes_region = 40",
                    "max_volumes_object = 3",
                    "max_radius = NaN",
                    "max_height = Infinity",
                    "max_speed = -Infinity",
                    "max_lifetime = nan",
                },
                "weather non-finite reads done"
            ),
        };
    }

    /// One `[Weather]` section through `WindModule.CreateWindVolumes`: the
    /// enabled verdict, the six resolved limits and every warning the reads
    /// wrote, in the order the replay compares them.
    static Scenario WeatherReads(string name, string[] ini, string done)
    {
        var scenario = new Scenario { Name = name };
        var log = new CapturingLog();
        var previous = LoggerProvider.LoggerFactory;
        LoggerProvider.LoggerFactory = new SingleLoggerFactory(log);
        try
        {
            var config = new IniConfigSource(WriteIni(string.Join("\n", ini))).Configs["Weather"];
            var store = WindModule.CreateWindVolumes(config);
            var limits = store.Limits;
            scenario.Lines.Add("weather enabled " + Verdict(store.Enabled));
            scenario.Lines.Add("weather max_volumes_region " + limits.MaxVolumesRegion);
            scenario.Lines.Add("weather max_volumes_object " + limits.MaxVolumesObject);
            scenario.Lines.Add("weather max_radius " + F32(limits.MaxRadius));
            scenario.Lines.Add("weather max_height " + F32(limits.MaxHeight));
            scenario.Lines.Add("weather max_speed " + F32(limits.MaxSpeed));
            scenario.Lines.Add("weather max_lifetime " + F32(limits.MaxLifetimeSeconds));
            Warned(scenario, log, done);
        }
        finally
        {
            LoggerProvider.LoggerFactory = previous;
        }

        return scenario;
    }

    #endregion
}
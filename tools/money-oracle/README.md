# Money oracle

Runs the pinned `SampleMoneyModule` — compiled from the pin as a single file —
against the pin's own `LLClientView`, `LLUDPServer` and `LLUDPClient`, and
writes the wire evidence under `fixtures/money` for Q614: the `EconomyData`
answer (shipped section and a custom one), the `MoneyBalanceReply` for a
matching balance request and the alert for a mismatched one, the module's
configuration verdicts (the same Nini reads the Rust `[Economy]` resolver
reproduces, including the exceptions the pin throws on bad values), and the
packet identities and id validation the UDP gate enforces. Every datagram is
decoded back through the pin's own `Packet.BuildPacket` and its fields are
checked before it is recorded, so the capture cannot drift from the module.

The reference root for the build must hold a **full** `OpenSim-Tranquillity`
clone at the pin: the pin's `Directory.Build.props` injects
Nerdbank.GitVersioning, which stops a shallow checkout with "Shallow clone
lacks the objects required to calculate version height" — the shared
`/home/cinder/Git/reference` checkout is depth-1 and cannot build. A local
`git clone` of any full clone of the pin works, and the oracle verifies the
root: its `OpenSim-Tranquillity` HEAD must equal the `REFERENCES.md` pin and
be clean.

It is not part of `cargo xtask check`. Set `FERROAN_REF` to the absolute
reference root for both the build and the run (the program rejects a
mismatch, and the shared reference root above is unusable). The fixture
records .NET 10.0.14; the host default rolls to a newer patch, so run the
built DLL with `--fx-version 10.0.14`:

```sh
FERROAN_REF=/abs/path/to/reference-root dotnet build tools/money-oracle/MoneyOracle.csproj
FERROAN_REF=/abs/path/to/reference-root dotnet exec --fx-version 10.0.14 \
  .scratch/money-oracle/Debug/MoneyOracle.dll /abs/path/to/fixtures/money
```

The run is reproducible: two runs over the same pin write identical bytes.
The harness primes each throttle bucket's first-drip skip (`TokenBucket.cs`
184 holds the first drip for 1000 clock seconds) and subscribes the
queue-empty no-ops `LLClientView`'s real constructor would have; the packet
classes, serializers and send path are the pin's own. The module's XmlRpc and
HTTP handlers compile but are not driven: this row is the registered surface
— the module name, the `[Economy]` reads, the two wire answers and the
charge properties.
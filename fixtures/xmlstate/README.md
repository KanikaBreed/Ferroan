# YEngine snapshot wrapper writer behaviour

`escape.txt` records the .NET writer behaviour the snapshot wrapper port
(Q283, P4.25b) reproduces, for the parts the pin's own capture never
exercises. The pin is Tranquillity Pin10
`7dbaf74dd6d4c520d31875b7e37a31fade29323a` (docs/REFERENCES.md); the C#
calls are `XMREngine.GetXMLState` (XMREngine.cs 1132-1170),
`XMRInstance.GetExecutionState` (XMRInstCapture.cs 57-218), the
`MigrateOutEventHandler` stream (XMRInstCapture.cs 225-232) and the value
`ToString` forms in LSL_Types.cs. .NET 10.0.15 produced the file — the
runtime the pin's harness ran on, which docs/found/Q342.md records for
tools/script-oracle; the oracle refuses any other runtime.

[tools/xmlstate-oracle](../../tools/xmlstate-oracle/Program.cs) is new
Ferroan code. It does not build Tranquillity; it calls only the BCL
(`XmlDocument`, `BinaryWriter`, `string.Format`) with the same argument
shapes and the same en-US culture the pin's calls use.

Every non-comment line is a section line, then tab-separated fields. A
recorded text is its UTF-16 code units as four-digit uppercase hex, and a
call that throws records the exception type name after `throw:`; the binary
section is lowercase hex bytes. Inputs and results are hex so a control
character survives the file.

- `shape` — the empty-element and attribute serialization of the elements
  `GetExecutionState` appends with no children (`<Plugins />`,
  `<EventQueue />`) and with attributes (`<Permissions ... />`,
  `<DetectParams ... />`), plus the text-node forms of `<Running>` and
  `<Snapshot>`: no declaration, insertion-ordered attributes, the ` />`
  empty form.
- `attr` — one attribute value through the pin's attribute calls, for a
  33-value matrix: what `XmlDocument.OuterXml` escapes and what it keeps.
- `text` — the same matrix as one text node, where the `<param>`,
  `<plugin>` and `<Snapshot>` texts ride.
- `binary` — `BinaryWriter.Write`'s bytes for the raw values
  `MigrateOutEventHandler` writes around the codec's arrays: the
  `"**newStateCode**"` marker string, ints (little-endian, 4 bytes), the
  empty closing string, a bool, and the two length forms of
  `Write(string)` — a 7-bit-encoded UTF-8 byte count (`c801` for 200
  `x`, `02c3a9` for one `é`), so a length counts bytes, not characters.
- `vector`, `rotation`, `lslfloat` — the composite texts the values' own
  `ToString` writes (LSL_Types.cs 180, 696, 3180-3183), each
  `string.Format` under the en-US provider, over the capture's own values
  first and then the rounding forms the six-decimal pattern produces: a
  third, negative zero, values past one million, both sides of a tie at
  the seventh decimal, subnormals and the non-finite forms.
- `typename` — the spelling `GetXMLObject` writes as a type attribute over
  a stand-in nested pair: nested types carry the `+` separator, and
  `FullName` and `ToString` answer the same string. The probe class sits
  in a namespace block on purpose: a `file`-scoped class would record a
  compiler-generated `<Program>hash__` prefix that changes every build.

The default and custom numeric texts are not re-recorded here:
[format-numbers](../format-numbers/README.md) commits the standard-format
outcomes of .NET 10.0.14 and [format-custom](../format-custom/README.md)
the custom-pattern ones; the wrapper's `Double`, `Single`, `Int32` and
`LSLFloat` texts are those formats. The document itself is not re-recorded
either: [script-oracle/snapshot.txt](../script-oracle/README.md) is the
pin's own capture of the rezzed states, and the integration test compares
the writer's output against it byte for byte.

Regenerate from this repository:

```
dotnet run --project tools/xmlstate-oracle -- fixtures/xmlstate/escape.txt
```

`crates/ferroan-scripting`'s unit tests in `src/state_doc.rs` and the
integration test `tests/state_write_oracle.rs` read this file; the
regenerated output must equal the committed one, since the oracle pins
both the runtime and the culture.
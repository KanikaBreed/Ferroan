// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using System;

// Q649: `HandleParcelDivide` (`LLClientView.cs` 10883-10890) rounds the
// divide packet's West, South and North with `(int)MathF.Round` and East with
// `(int)Math.Round`, the double overload, and invokes `OnParcelDivideRequest`
// with the four. The packet's fields are floats, so the question the port has
// to answer is whether the promotion to double moves any answer, and what the
// cast does to the three values Rust's `as i32` also has to reproduce: NaN, an
// infinity, and a finite value past the `int` range.
//
// `crates/ferroan-client/src/circuit.rs`'s one `divide_bound` is
// `value.round_ties_even() as i32`, and
// `circuit_tests::the_parcel_divide_forwards_its_four_bounds` takes its
// expected values from this run. The recorded output is `round.txt` beside
// this file; the run is
//
//     dotnet run -c Release --project tools/parcel-divide-oracle/probe/round.csproj
//
// The answers are .NET's, not the pin's: this needs no reference checkout and
// builds nothing of Tranquillity's. The recorded run is .NET 10.0.15, which
// `round.txt` names, and a runtime that changed any of the fifteen would make
// the recording stale rather than the port wrong.
float[] fvals =
[
    float.NaN,
    float.PositiveInfinity,
    float.NegativeInfinity,
    255.5f,
    256.5f,
    -0.5f,
    0.5f,
    1.5f,
    2.5f,
    -2.5f,
    3e9f,
    -3e9f,
    2147483520f,
    2147483648f,
    -2147483648f,
];

Console.WriteLine("runtime: " + System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription);
foreach (float f in fvals)
{
    int mathf;
    int math;
    int raw;
    try { mathf = (int)MathF.Round(f); } catch (Exception e) { mathf = int.MinValue; Console.Write($"[threw {e.GetType().Name}]"); }
    try { math = (int)Math.Round((double)f); } catch (Exception e) { math = int.MinValue; Console.Write($"[threw {e.GetType().Name}]"); }
    try { raw = (int)f; } catch (Exception e) { raw = int.MinValue; Console.Write($"[threw {e.GetType().Name}]"); }
    Console.WriteLine($"{f,-16} MathF.Round={mathf,-12} Math.Round={math,-12} raw={raw,-12} agree={(mathf == math)}");
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// rsa-colour.txt: P4.F1.10's RSA and colour cases (Q344): one llSay line per case on
// channel 0, the case name and the answer, written with its channel and bytes. The
// script is rsa-colour.lsl and the name and expression of every line is
// rsa-colour-cases.txt, from the same list. The Rust compare in
// crates/ferroan-scripting/tests/rsa_colour.rs replays every case on the Ferroan
// engine and reads the same text back.
//
// The run is `RunSaidCases`, the said-case run of P4.F1.2 onward: floats are said
// through the script's own F and V functions, which write an exact text of sign,
// 24-bit significand and power of two, so an answer one ulp off the pin does not
// match. Every line says `(string)(expr)`, the form the int set uses: the row answers
// three types - `llSignRSA` a string, `llVerifyRSA` an integer and `V(...)` a string -
// and LSL will not concatenate a string with an integer. A signature is said as the
// base64 text `llSignRSA` answers, which is the byte-exact comparison: the pin signs
// with .NET's `RSA.SignData` under PKCS#1 v1.5, which is deterministic, so the same key,
// data and algorithm answer the same text on every run.
//
// The key is a throwaway 2048-bit pair generated for this row and held in the prelude
// below, not a credential and not a secret: it guards nothing, and it is what makes
// the recording reproducible. `ImportFromPem` reads four PEM labels; the prelude builds
// the PKCS#8 private block and the SubjectPublicKeyInfo block the cases name, plus a
// third that carries the public body under a private label, which the pin refuses.
// The two PKCS#1 blocks - the same pair under `RSA PRIVATE KEY` and
// `RSA PUBLIC KEY`, the encodings .NET 10.0.15's own exporters write, measured in
// `docs/found/Q344.md` - join them for the four label cases the second
// first-pass review asked for.
// The marker-and-count FIX round of 11 December adds three more blocks to the
// prelude: the private and public blocks with no line break after the end
// marker (`privKeyTight`, `pubKeyTight`, the shape the glued-character cases
// build), and one real `ENCRYPTED PRIVATE KEY` block over the same pair
// (`encryptedPem`, encrypted once with this host's openssl - PBES2,
// AES-256-CBC - and decrypt-verified back to a key with the pair's public
// half; the exact commands, the throwaway passphrase and the recipe that
// reproduces both from committed material are recorded at `EncPrivBody`
// below, and the .NET 10 runtime's RSA exports no encrypted-PKCS#8 PEM on
// this SDK). The scan never decodes the encrypted block and the pin's
// `ImportPem` never decrypts it; its label and its body's base64 validity are
// what the cases measure, and `docs/found/Q344.md` records the runtime source
// that settles the count.
// Each block is held as its 64-character lines joined with `+` and a `\n` between them,
// which is the form a PEM is written in. The pin's compiler was measured to accept a
// single 1216-character string literal, so the split is the readable form and not a way
// round a limit. The six layout variants of the PEM FIX round (one-line bodies,
// a 76-column wrap and two-space indented bodies of each block) are generated
// from the same two body arrays, the one-line bodies chunked at 512 characters
// so no literal passes the measured limit; the run-time string is one line
// either way, and the trailing-text and two-keys cases concatenate at run time.
// The four data strings are a fixed ASCII one, a non-ASCII one
// built with `llChar` the way the strings run builds them, a lone surrogate
// built with `iwInt2Char(55296)`, and a high-low pair built with
// `iwInt2Char(55296) + iwInt2Char(56832)`, the calls the strings run already
// records, so the source stays ASCII. The first two hash the same bytes on
// both sides. The last two do not unless `functions/rsa.rs` maps them: the
// pin hashes `Encoding.UTF8.GetBytes(data)` (20764) and .NET's encoder writes
// U+FFFD for an unpaired surrogate, while the engine hands a pure result's
// three-byte encoding of that unit over unchanged - `strings.txt`'s
// `i2c.surro` line is the pin's own `efbfbd` for `iwInt2Char(55296)` on the
// chat path, recorded by P4.F1.7. The pair is the second departure and the
// seventh self-review round's find: the pin's VM is a C# interpreter that
// holds the LSL string as a .NET string and concatenates with .NET's `+`
// (`Op_Concat`, `Interpreter.Actions.cs` 1747-1756), so the two units are one
// valid pair inside it and the encoder writes the four bytes of U+10200, while
// the engine hands the two units' three-byte encodings over - six bytes where
// the pin hashes four. The mapping joins the pair before it hashes; the probe
// at `.scratch/pairprobe` measured both answers on .NET 10.0.15 and the
// recording's `sign_surrogate_pair` pins the pair's signature end to end.
//
// The verify cases chain a sign into the verify they test, because the signature a
// real script verifies is one it made. That is not a round trip through Ferroan: the
// recorded value is what the pin answered, and the sign cases above already pin
// Ferroan's own signature bytes to the pin's, so a chained 1 in the replay is Ferroan
// verifying the pin's signature. Three cases break the chain on purpose - another
// algorithm's signature, another datum, and the key as the data - and each must answer
// 0, which is what makes the hash and the data part of the comparison rather than the
// key alone.
//
// None of the three `os`/`iw` names is gated: `osTemperature2sRGB` (11960-11986),
// `iwColorConvert` (18245-18256) and `iwNameToColor` (18257-18262) carry no `OsslCheck`,
// so the run records their bodies whatever `AllowOSFunctions` says and the gate is not
// part of this row's evidence - Q418's `ossl` set records it for the names that do check
// it. Ferroan's engine declares all three at their full length through the routing patch,
// so the same source compiles on both sides.
//
// `llSRGB2Linear` is the one spelling of the row the pinned SLua compiler does not
// declare: its `builtins.txt` carries `llLinear2sRGB`, `llSignRSA`, `llVerifyRSA` and
// `llsRGB2Linear`, and no `llSRGB2Linear`. The script therefore calls `llsRGB2Linear`,
// which the pin forwards to `llSRGB2Linear` at 21550, so both engines run the same body
// and the recording still compares it. Neither engine's compiler declares that
// spelling, because builtins.txt is the compiler's name authority on both sides and the
// pin's tree substitutes no file of its own, so this is not a gap in the recording.
// docs/found/Q344.md records that and the Phlox-versus-builtins argument order of the
// two RSA declarations, which agrees on every argument because all seven are strings.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class RsaColourSet : RecordingSet
    {
        public override string Name => "rsa-colour";

        public override string Record(string revision, bool yengine) =>
            RunSaidCases(revision, yengine, "rsa-colour", RsaColourScript(), RsaColourCases.Length);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("rsa-colour.lsl", RsaColourScript()),
                ("rsa-colour-cases.txt", CasesText(RsaColourCases)),
            };
    }

    // ── RSA and colour (P4.F1.10) ─────────────────────────────────────────────

    // The fixed throwaway 2048-bit key pair of this row, as .NET 10.0.15 exported
    // them: the PKCS#8 private body and the SubjectPublicKeyInfo public body, each
    // held as its 64-character lines. Every PEM the prelude declares is built from
    // these two arrays, so the key text exists once in this file however many
    // layouts the cases name.
    /// <summary>The private body's 64-character lines, last one shorter.</summary>
    private static readonly string[] PrivBody =
    {
        "MIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQCp1jG1HPmVXL5y",
        "oqN6ldGy3UATZq9SOsm9xvVZ08mb0X9TYkubdcOxFcnhbrdAZ/XbWFch2x5dR+2x",
        "RaViPToPtkivA4+YT7MrjQiXc8oS/ql6Rgv5VWEQ3gHQVrfOjBbguCydYXEY1f9D",
        "ASzG4D4wZpGjJYzYGqcbSAQ0xv0DRIZGxknKvY34I1lrsJu+smusASpL3hRQkdMV",
        "Af+UMdNZfblv6S5BkCrl2fzExnVUahZjfVXr/kdGXLRfAjnyROPfNQhsLVgh7wmw",
        "uvP1B9zXM1eThefi8tacx/ZBIIc4Sh3ixVWNQxZy56CJxZjVJLQZ8wEs8okYojEv",
        "E5+NMgwzAgMBAAECggEABe5sTGSRD6pUuTD85jcW3IxL98fj4sp/nGUdnhMYPQNG",
        "bLJHubIvMQWo+0dTY9ukA0Xei4wl6O2uKD0qcKsUVmzwG0ygiZoFXXjOqAHSbAwz",
        "/W7QB3ErGdyAnuoOzH12ZXq8WoxT16FoCZfTT7Up9theL1IMZslN5+7OVsy5FJGt",
        "Y+l0N8XUDrESgNfSGU1otvQO5DUZ0LAUIO6de7xxnIdZsdshXtHBkOU6FJT3x81t",
        "+YMFk6wQxNNpUx5LpjJ9p1LZGmmYLPezDy+kaOQwAgIef/r3whZ/5hYsD5G9F9O1",
        "8Dl4I5i3pYTa/1aIS3r03OJI/CrQ0uJnpBF5BUDygQKBgQDuFQWSuwobfPtUC74U",
        "xiHrpn+fDqb2tVPyE4KXhebxS68DeWWvroGfyM7QvdgjFaz2WexzqrBFb+f7rvoK",
        "SE9mlWQ3ZEKaFpjxIRbdgDC973X5PtlBLgJDG+nYxVJFethvFWCVLWHpsQTj1q/T",
        "wZvTZlkuJ72NRoERd9RdM/yawwKBgQC2nlSy/K50kgawyBwTDysS0PwaYErA+W4y",
        "I9G5wXuWg6IrfkAz/8hCVra6i0mjlcGUTL4sOLXA9IAz4s8llk120mTyRAOBzoEh",
        "5vBehFfH3WQC6qgHDBvAWzvUAWA2eC/OwO7G91yP1EMjT4CmKOoabvnlFttN3K9K",
        "1iv9JQBR0QKBgQCZzDqtbuY4m6Q/xtYj1VpUQFpxBaYV+U0hNDlIaNenSJzmQaXO",
        "t4xFDBOOBRV6lKYG/lAg6EK2mHPjwkUEH3IrcpYqsjnUEIT8P8Plksnp6KbtPAxc",
        "brxHXeDSh6V9/L2UBNs/gvGdZR0jkaxDvu5KwfMaPdHVUZZPEnm9O7gSwQKBgGHF",
        "w3NQ9dZTmGFtwhoyNM2ONmuowl0vLmCJ7O+XN6QONfUzUwyEFaPu6UZW7MY4l7ve",
        "mrLyad01Cq688EsffbnwSzuqTnZhKaINEwSHtre7QKCPIgcj5HfIYO/RDMIc9vur",
        "MCw2o8gdzRRKrIZJwY0FfaW55xB45yEaKdMOzG0BAoGBAL3wQprIlD0aQixiwWN1",
        "SjvaxdiM7tOKluULsYlr3gJeb3lUnAmMM+x/orieprwYhv3X7/sVV8JCrXcmyD3w",
        "g2MeVFqxf5Q20TESUbrMqh820lnZry4v9IF1U72WqfGIJBtAqqrm0LAq2tS4f9rJ",
        "0k4Hd7s6tBCdYJfj/UnYTe0w"
    };

    /// <summary>The public body's 64-character lines, last one shorter.</summary>
    private static readonly string[] PubBody =
    {
        "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAqdYxtRz5lVy+cqKjepXR",
        "st1AE2avUjrJvcb1WdPJm9F/U2JLm3XDsRXJ4W63QGf121hXIdseXUftsUWlYj06",
        "D7ZIrwOPmE+zK40Il3PKEv6pekYL+VVhEN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+",
        "MGaRoyWM2BqnG0gENMb9A0SGRsZJyr2N+CNZa7CbvrJrrAEqS94UUJHTFQH/lDHT",
        "WX25b+kuQZAq5dn8xMZ1VGoWY31V6/5HRly0XwI58kTj3zUIbC1YIe8JsLrz9Qfc",
        "1zNXk4Xn4vLWnMf2QSCHOEod4sVVjUMWcuegicWY1SS0GfMBLPKJGKIxLxOfjTIM",
        "MwIDAQAB"
    };
    /// <summary>The private body's PKCS#1 (`RSA PRIVATE KEY`) 64-character lines, last one shorter. .NET 10.0.15's `ExportRSAPrivateKeyPem` over the pair above; `docs/found/Q344.md` records the probe that wrote them.</summary>
    private static readonly string[] PrivPkcs1Body =
    {
        "MIIEpAIBAAKCAQEAqdYxtRz5lVy+cqKjepXRst1AE2avUjrJvcb1WdPJm9F/U2JL",
        "m3XDsRXJ4W63QGf121hXIdseXUftsUWlYj06D7ZIrwOPmE+zK40Il3PKEv6pekYL",
        "+VVhEN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+MGaRoyWM2BqnG0gENMb9A0SGRsZJ",
        "yr2N+CNZa7CbvrJrrAEqS94UUJHTFQH/lDHTWX25b+kuQZAq5dn8xMZ1VGoWY31V",
        "6/5HRly0XwI58kTj3zUIbC1YIe8JsLrz9Qfc1zNXk4Xn4vLWnMf2QSCHOEod4sVV",
        "jUMWcuegicWY1SS0GfMBLPKJGKIxLxOfjTIMMwIDAQABAoIBAAXubExkkQ+qVLkw",
        "/OY3FtyMS/fH4+LKf5xlHZ4TGD0DRmyyR7myLzEFqPtHU2PbpANF3ouMJejtrig9",
        "KnCrFFZs8BtMoImaBV14zqgB0mwMM/1u0AdxKxncgJ7qDsx9dmV6vFqMU9ehaAmX",
        "00+1KfbYXi9SDGbJTefuzlbMuRSRrWPpdDfF1A6xEoDX0hlNaLb0DuQ1GdCwFCDu",
        "nXu8cZyHWbHbIV7RwZDlOhSU98fNbfmDBZOsEMTTaVMeS6YyfadS2RppmCz3sw8v",
        "pGjkMAICHn/698IWf+YWLA+RvRfTtfA5eCOYt6WE2v9WiEt69NziSPwq0NLiZ6QR",
        "eQVA8oECgYEA7hUFkrsKG3z7VAu+FMYh66Z/nw6m9rVT8hOCl4Xm8UuvA3llr66B",
        "n8jO0L3YIxWs9lnsc6qwRW/n+676CkhPZpVkN2RCmhaY8SEW3YAwve91+T7ZQS4C",
        "Qxvp2MVSRXrYbxVglS1h6bEE49av08Gb02ZZLie9jUaBEXfUXTP8msMCgYEAtp5U",
        "svyudJIGsMgcEw8rEtD8GmBKwPluMiPRucF7loOiK35AM//IQla2uotJo5XBlEy+",
        "LDi1wPSAM+LPJZZNdtJk8kQDgc6BIebwXoRXx91kAuqoBwwbwFs71AFgNngvzsDu",
        "xvdcj9RDI0+ApijqGm755RbbTdyvStYr/SUAUdECgYEAmcw6rW7mOJukP8bWI9Va",
        "VEBacQWmFflNITQ5SGjXp0ic5kGlzreMRQwTjgUVepSmBv5QIOhCtphz48JFBB9y",
        "K3KWKrI51BCE/D/D5ZLJ6eim7TwMXG68R13g0oelffy9lATbP4LxnWUdI5GsQ77u",
        "SsHzGj3R1VGWTxJ5vTu4EsECgYBhxcNzUPXWU5hhbcIaMjTNjjZrqMJdLy5giezv",
        "lzekDjX1M1MMhBWj7ulGVuzGOJe73pqy8mndNQquvPBLH3258Es7qk52YSmiDRME",
        "h7a3u0CgjyIHI+R3yGDv0QzCHPb7qzAsNqPIHc0USqyGScGNBX2luecQeOchGinT",
        "DsxtAQKBgQC98EKayJQ9GkIsYsFjdUo72sXYjO7TipblC7GJa94CXm95VJwJjDPs",
        "f6K4nqa8GIb91+/7FVfCQq13Jsg98INjHlRasX+UNtExElG6zKofNtJZ2a8uL/SB",
        "dVO9lqnxiCQbQKqq5tCwKtrUuH/aydJOB3e7OrQQnWCX4/1J2E3tMA=="
    };

    /// <summary>The public body's PKCS#1 (`RSA PUBLIC KEY`) 64-character lines, last one shorter. .NET 10.0.15's `ExportRSAPublicKeyPem` over the pair above.</summary>
    private static readonly string[] PubPkcs1Body =
    {
        "MIIBCgKCAQEAqdYxtRz5lVy+cqKjepXRst1AE2avUjrJvcb1WdPJm9F/U2JLm3XD",
        "sRXJ4W63QGf121hXIdseXUftsUWlYj06D7ZIrwOPmE+zK40Il3PKEv6pekYL+VVh",
        "EN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+MGaRoyWM2BqnG0gENMb9A0SGRsZJyr2N",
        "+CNZa7CbvrJrrAEqS94UUJHTFQH/lDHTWX25b+kuQZAq5dn8xMZ1VGoWY31V6/5H",
        "Rly0XwI58kTj3zUIbC1YIe8JsLrz9Qfc1zNXk4Xn4vLWnMf2QSCHOEod4sVVjUMW",
        "cuegicWY1SS0GfMBLPKJGKIxLxOfjTIMMwIDAQAB"
    };

    /// <summary>The encrypted PKCS#8 body's 64-character lines, last one shorter. An `ENCRYPTED PRIVATE KEY` block over the same pair; the .NET 10 runtime's RSA exports no encrypted-PKCS#8 PEM on this SDK, so openssl wrote it, and this array is the committed copy. Generation and the decrypt verification reproduce from committed material alone, by the recipe below. Generation: take the row's PKCS#8 DER - the base64 decode of the committed `privKey` body in `fixtures/script-oracle/rsa-colour.lsl` - write it as `plain-priv.der`, and run `openssl pkcs8 -topk8 -inform DER -in plain-priv.der -outform PEM -passout pass:ferroan-q344`. The generating host's `openssl version` reports 4.1.1 (1 December 2026); no `-v2` flags are given, so the host's default KDF applies, and `openssl asn1parse` over the committed block reads PBES2, PBKDF2 with a 16-byte salt and 2048 iterations, the hmacWithSHA256 PRF and aes-256-cbc with a 16-byte IV - all of them parameters inside the committed body. The passphrase is a throwaway password for a throwaway disclosed key, not a credential. Verification: reassemble the block from this array (`-----BEGIN ENCRYPTED PRIVATE KEY-----`, the lines above, `-----END ENCRYPTED PRIVATE KEY-----`) and run `openssl pkcs8 -inform PEM -in <block> -passin pass:ferroan-q344 -outform DER`; on that line's openssl the output is PKCS#1, not PKCS#8, and `openssl pkey -inform DER -in <it> -pubout` matched `openssl pkey -inform DER -in plain-priv.der -pubout` byte for byte - the pair's public half - a comparison re-run from this array alone when the recipe was recorded. The pin never decrypts the block: `ImportPem` counts it toward the count only when its body base64-decodes, throwing the encrypted-key exception when the counted block stands alone and the ambiguous-key one beside an importable block or twice over (`docs/found/Q344.md` records the runtime source and the probe).</summary>
    private static readonly string[] EncPrivBody =
    {
        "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"
    };


    /// <summary>
    /// The LSL value of one PEM block: the begin marker, the body literals as
    /// given (each already carrying its own escapes), and the end marker,
    /// with a line break after it unless <paramref name="trailingNewLine"/>
    /// says the block ends at the marker's last dash - the tight shape the
    /// glued-character cases of the marker round build. The literals are
    /// joined with <c> + </c> exactly as the recording's first declarations
    /// were written, so the canonical blocks keep their text.
    /// </summary>
    private static string PemValue(string label, IEnumerable<string> bodyLiterals, bool trailingNewLine = true) =>
        "\"-----BEGIN " + label + "-----\\n\" + " + string.Join(" + ", bodyLiterals) + " + \"-----END " + label + "-----" + (trailingNewLine ? "\\n" : "") + "\"";

    /// <summary>One 64-character body line as an LSL literal carrying its newline.</summary>
    private static string BodyLine(string line) => "\"" + line + "\\n\"";

    /// <summary>The body as one line, chunked so no LSL literal passes the length
    /// the pin's compiler was measured to accept (1216 characters; the chunks
    /// here are at most 512) - the run-time string is still one line.</summary>
    private static IEnumerable<string> OneLineChunks(string joined)
    {
        for (int i = 0; i < joined.Length; i += 512)
        {
            string chunk = joined.Substring(i, Math.Min(512, joined.Length - i));
            // The last chunk carries the newline that ends the one-line body, so
            // the run-time value is begin marker, one body line, end marker.
            yield return "\"" + chunk + (i + 512 >= joined.Length ? "\\n" : "") + "\"";
        }
    }

    /// <summary>The body re-wrapped at <paramref name="width"/> columns.</summary>
    private static IEnumerable<string> WrappedLines(string joined, int width)
    {
        for (int i = 0; i < joined.Length; i += width)
            yield return BodyLine(joined.Substring(i, Math.Min(width, joined.Length - i)));
    }

    /// <summary>
    /// The LSL prelude: the two canonical blocks, the third that carries the
    /// public body under the private label, the two PKCS#1 blocks of the same
    /// pair, the six layout variants the
    /// PEM FIX cases name - one-line bodies, a 76-column wrap and two-space
    /// indented bodies of each block - and the marker round's three: the two
    /// tight blocks with no line break after the end marker, and the real
    /// encrypted PKCS#8 block. The trailing-text, two-keys and every glued
    /// case concatenate at run time instead, so they need no literal of their
    /// own beyond the tight blocks.
    /// </summary>
    private static string RsaColourPrelude()
    {
        string privJoined = string.Concat(PrivBody);
        string pubJoined = string.Concat(PubBody);
        var sb = new StringBuilder();
        sb.Append("        string privKey = ").Append(PemValue("PRIVATE KEY", PrivBody.Select(BodyLine))).Append("\n            ;\n");
        sb.Append("        string pubKey = ").Append(PemValue("PUBLIC KEY", PubBody.Select(BodyLine))).Append(";\n");
        sb.Append("        string mismatchedPem = ").Append(PemValue("PRIVATE KEY", PubBody.Select(BodyLine))).Append(";\n");
        sb.Append("        string privKeyOneLine = ").Append(PemValue("PRIVATE KEY", OneLineChunks(privJoined))).Append(";\n");
        sb.Append("        string privKeyWidth76 = ").Append(PemValue("PRIVATE KEY", WrappedLines(privJoined, 76))).Append(";\n");
        sb.Append("        string privKeyIndented = ").Append(PemValue("PRIVATE KEY", PrivBody.Select(l => BodyLine("  " + l)))).Append(";\n");
        sb.Append("        string pubKeyOneLine = ").Append(PemValue("PUBLIC KEY", OneLineChunks(pubJoined))).Append(";\n");
        sb.Append("        string pubKeyWidth76 = ").Append(PemValue("PUBLIC KEY", WrappedLines(pubJoined, 76))).Append(";\n");
        sb.Append("        string pubKeyIndented = ").Append(PemValue("PUBLIC KEY", PubBody.Select(l => BodyLine("  " + l)))).Append(";\n");
        sb.Append("        string privKeyPkcs1 = ").Append(PemValue("RSA PRIVATE KEY", PrivPkcs1Body.Select(BodyLine))).Append(";\n");
        sb.Append("        string pubKeyPkcs1 = ").Append(PemValue("RSA PUBLIC KEY", PubPkcs1Body.Select(BodyLine))).Append(";\n");
        sb.Append("        string privKeyTight = ").Append(PemValue("PRIVATE KEY", PrivBody.Select(BodyLine), trailingNewLine: false)).Append(";\n");
        sb.Append("        string pubKeyTight = ").Append(PemValue("PUBLIC KEY", PubBody.Select(BodyLine), trailingNewLine: false)).Append(";\n");
        sb.Append("        string encryptedPem = ").Append(PemValue("ENCRYPTED PRIVATE KEY", EncPrivBody.Select(BodyLine))).Append(";\n");
        sb.Append("        string data = \"Ferroan Q344 RSA test data\";\n");
        sb.Append("        string wide = \"Ferroan \" + llChar(233) + llChar(255) + \" \" + llChar(26085);\n");
        sb.Append("        string lone = iwInt2Char(55296);\n");
        sb.Append("        string pair = iwInt2Char(55296) + iwInt2Char(56832);\n");
        return sb.ToString();
    }

    /// <summary>
    /// The 209 cases, in the order the script says them: 68 for the two RSA functions (36 sign, 32
    /// verify - the ten the PEM-layout FIX added are five on each side, the four the
    /// PKCS#1-label round added are two on each side, the eighteen the
    /// marker-and-count FIX of 11 December added are ten on the sign side and
    /// eight on the verify side, and the one the seventh self-review round of
    /// 11 December added is on the sign side), 23 for the sRGB conversions
    /// and the round trip between them (12 linear, 9 sRGB, 2 round trip), 11 for the blackbody fit,
    /// 36 for the colour-space conversions and 71 for the name table: the
    /// 44 earlier cases - the 29 of the 175 entries they reach between them,
    /// every shape the spellings, the spaces and the boundaries give, and the
    /// two code points whose case fold is an ASCII letter and which the pin's
    /// lookup does not fold - plus the 27 system-colour entries the ninth
    /// self-review round of 11 December measured the recording never reached,
    /// appended after the earlier 182 answers so no recorded position moves. Every input is a literal or made at run time like the vector cases. The one
    /// function a case calls outside this row is `iwInt2Char`, which P4.F1.7 delivers and the strings
    /// recording already runs, so the Rust compare can replay each one.
    /// </summary>
    private static readonly (string Name, string Expr)[] RsaColourCases =
    {
        ("sign_sha1", "llSignRSA(data, privKey, \"SHA1\")"),
        ("sign_sha256", "llSignRSA(data, privKey, \"SHA256\")"),
        ("sign_sha384", "llSignRSA(data, privKey, \"SHA384\")"),
        ("sign_sha512", "llSignRSA(data, privKey, \"SHA512\")"),
        ("sign_sha224", "llSignRSA(data, privKey, \"SHA224\")"),
        ("sign_bad_algorithm", "llSignRSA(data, privKey, \"NOPE\")"),
        ("sign_empty_algorithm", "llSignRSA(data, privKey, \"\")"),
        ("sign_lower_algorithm", "llSignRSA(data, privKey, \"sha384\")"),
        // U+017F LATIN SMALL LETTER LONG S, which String.ToUpper maps to S, so the
        // pin's switch takes this name and signs with SHA256. llChar(383) builds it
        // at run time rather than as a literal, so the generated script stays ASCII
        // and the case measures the LSL-to-.NET string path as well as the switch.
        ("sign_long_s_sha256", "llSignRSA(data, privKey, llChar(383) + \"ha256\")"),
        ("sign_bad_pem", "llSignRSA(data, \"not a pem\", \"SHA256\")"),
        ("sign_empty_pem", "llSignRSA(data, \"\", \"SHA256\")"),
        ("sign_public_pem", "llSignRSA(data, pubKey, \"SHA256\")"),
        ("sign_mismatched_pem", "llSignRSA(data, mismatchedPem, \"SHA256\")"),
        ("sign_wide_sha256", "llSignRSA(wide, privKey, \"SHA256\")"),
        // The pin hashes `Encoding.UTF8.GetBytes(data)` (20764), and .NET's UTF-8
        // encoder writes U+FFFD for an unpaired surrogate, so the pin signs the
        // three bytes EF BF BD while the engine hands the unit's own three-byte
        // encoding over unchanged; `functions/rsa.rs` maps one to the other before
        // it hashes, and docs/found/Q344.md records the measurement. Both cases are
        // signs and not verifies: a chained verify answers 1 whichever bytes either
        // side hashed, so only a signature text read back against the recording can
        // fail here. The second puts the unit first, so a mapping anchored at the
        // end of the argument cannot pass it.
        ("sign_lone_surrogate", "llSignRSA(lone, privKey, \"SHA256\")"),
        ("sign_lone_surrogate_then_text", "llSignRSA(lone + \"x\", privKey, \"SHA256\")"),
        // The pair is the pin's own joined form and the seventh self-review
        // round's find: the pin's VM holds the LSL string as a .NET string,
        // the two units are one valid pair inside it, and `GetBytes` writes
        // the four bytes of U+10200 while the engine hands the two units'
        // three-byte encodings over - six bytes where the pin hashes four.
        // The probe at `.scratch/pairprobe` measured the pin's signature for
        // this exact shape, its own lone control answering the recording's
        // `sign_lone_surrogate` line as the probe's self-check, and a
        // per-unit mapping answers two replacements' signature and fails
        // here, which is the case's whole work.
        ("sign_surrogate_pair", "llSignRSA(pair, privKey, \"SHA256\")"),
        ("sign_empty_data", "llSignRSA(\"\", privKey, \"SHA256\")"),
        ("sign_sha256_repeat", "llSignRSA(data, privKey, \"SHA256\")"),
        // The five PEM-layout cases the independent review of 10 Dec asked
        // for, on the sign side: the same fixed key re-laid out the ways
        // .NET's ImportFromPem reads, and the one argument it refuses. The
        // first four must answer the signature `sign_sha256` already
        // answers - the same key, datum and algorithm under PKCS#1 v1.5 is
        // deterministic - and a port still reading strict 64-column RFC 7468
        // answers the empty string for each of them. The fifth holds two
        // blocks in one argument, which .NET refuses with "The input
        // contains multiple keys", so the pin answers "" and the recording
        // pins that.
        ("sign_one_line_body", "llSignRSA(data, privKeyOneLine, \"SHA256\")"),
        ("sign_width76", "llSignRSA(data, privKeyWidth76, \"SHA256\")"),
        ("sign_trailing_text", "llSignRSA(data, privKey + \"\\ntrailing text after the block\\n\", \"SHA256\")"),
        ("sign_indented_body", "llSignRSA(data, privKeyIndented, \"SHA256\")"),
        ("sign_two_keys", "llSignRSA(data, privKey + pubKey, \"SHA256\")"),
        // The two PKCS#1 labels on the sign side, the four-label claim's own
        // cases: .NET 10.0.15's ImportFromPem reads `RSA PRIVATE KEY` as PKCS#1
        // and signs the same deterministic signature `sign_sha256` answers, and
        // reads `RSA PUBLIC KEY` and then fails in SignData on a key with no
        // private half, which the body's catch turns into "".
        ("sign_pkcs1_private", "llSignRSA(data, privKeyPkcs1, \"SHA256\")"),
        ("sign_pkcs1_public", "llSignRSA(data, pubKeyPkcs1, \"SHA256\")"),
        // The ten cases of the marker-and-count FIX round, on the sign side.
        // The first three are the pin's answers to the runtime's begin-marker
        // rule - the one character before the marker must be a space, a tab,
        // a CR or an LF, and text glued to the marker without one refuses the
        // block - and the middle three are the end-marker rule: two or more
        // characters glued after the end marker refuse the block and let the
        // scan carry on past it (the sixth case is a refused block whose
        // valid twin then imports, which is the resume the runtime performs
        // and a count-both-blocks port refuses), while exactly one glued
        // character is still read, the runtime's `Length - 1` bound. The last
        // four are the encrypted count: an `ENCRYPTED PRIVATE KEY` block
        // counts toward the count in either order, twice over, and alone.
        // Every accepted answer here is the signature `sign_sha256` already
        // answers, PKCS#1 v1.5 signing being deterministic, and every refusal
        // is the empty string the pin's catch answers; docs/found/Q344.md
        // records the runtime source and the .NET 10.0.15 probe behind each.
        ("sign_prefixed_marker", "llSignRSA(data, \"key: \" + privKey, \"SHA256\")"),
        ("sign_cr_before_marker", "llSignRSA(data, llChar(13) + privKey, \"SHA256\")"),
        ("sign_glued_before_marker", "llSignRSA(data, \"key:\" + privKey, \"SHA256\")"),
        ("sign_glued_after_end", "llSignRSA(data, privKeyTight + \"|v2\", \"SHA256\")"),
        ("sign_glued_one_after_end", "llSignRSA(data, privKeyTight + \"|\", \"SHA256\")"),
        ("sign_glued_block_then_valid", "llSignRSA(data, privKeyTight + \"|v2\\n\" + privKey, \"SHA256\")"),
        ("sign_encrypted_plus_key", "llSignRSA(data, encryptedPem + privKey, \"SHA256\")"),
        ("sign_key_plus_encrypted", "llSignRSA(data, privKey + encryptedPem, \"SHA256\")"),
        ("sign_two_encrypted", "llSignRSA(data, encryptedPem + encryptedPem, \"SHA256\")"),
        ("sign_encrypted_only", "llSignRSA(data, encryptedPem, \"SHA256\")"),
        ("verify_sha1", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA1\"), pubKey, \"SHA1\")"),
        ("verify_sha256", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), pubKey, \"SHA256\")"),
        ("verify_sha384", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA384\"), pubKey, \"SHA384\")"),
        ("verify_sha512", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA512\"), pubKey, \"SHA512\")"),
        ("verify_sha224", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), pubKey, \"SHA224\")"),
        // The same name through llVerifyRSA's own switch (20780-20788), signed under
        // the plain spelling so a 1 is the pin accepting the long s and a 0 its
        // refusing.
        ("verify_long_s_sha256", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), pubKey, llChar(383) + \"ha256\")"),
        ("verify_bad_algorithm", "llVerifyRSA(data, \"\", pubKey, \"NOPE\")"),
        ("verify_bad_signature", "llVerifyRSA(data, \"!!!\", pubKey, \"SHA256\")"),
        ("verify_incomplete_b64", "llVerifyRSA(data, \"YQ\", pubKey, \"SHA256\")"),
        ("verify_empty_signature", "llVerifyRSA(data, \"\", pubKey, \"SHA256\")"),
        ("verify_short_signature", "llVerifyRSA(data, \"YWJj\", pubKey, \"SHA256\")"),
        ("verify_bad_pem", "llVerifyRSA(data, \"YWJj\", \"not a pem\", \"SHA256\")"),
        ("verify_cross_algorithm", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA384\"), pubKey, \"SHA256\")"),
        ("verify_wrong_data", "llVerifyRSA(wide, llSignRSA(data, privKey, \"SHA256\"), pubKey, \"SHA256\")"),
        ("verify_private_pem", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), privKey, \"SHA256\")"),
        ("verify_data_is_key", "llVerifyRSA(pubKey, llSignRSA(data, privKey, \"SHA256\"), pubKey, \"SHA256\")"),
        ("verify_form_feed", "llVerifyRSA(data, llGetSubString(llSignRSA(data, privKey, \"SHA256\"), 0, 99) + llChar(12) + llGetSubString(llSignRSA(data, privKey, \"SHA256\"), 100, 10000), pubKey, \"SHA256\")"),
        // The same five layouts on the verify side, where the key argument
        // is the public block: the four accepted layouts must answer 1 over
        // a chained signature made under the canonical private key, and the
        // two blocks in one argument must answer 0, which is what .NET's
        // refusal becomes through the body's catch.
        ("verify_one_line_body", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), pubKeyOneLine, \"SHA256\")"),
        ("verify_width76", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), pubKeyWidth76, \"SHA256\")"),
        ("verify_trailing_text", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), pubKey + \"\\ntrailing text\\n\", \"SHA256\")"),
        ("verify_indented_body", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), pubKeyIndented, \"SHA256\")"),
        ("verify_two_keys", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), pubKey + privKey, \"SHA256\")"),
        // The two PKCS#1 labels on the verify side: a chained signature under
        // the canonical private key must verify against both, the public block
        // directly and the private block through its public half - which is
        // what the pin's ImportFromPem gives VerifyData from either label.
        ("verify_pkcs1_public", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), pubKeyPkcs1, \"SHA256\")"),
        ("verify_pkcs1_private", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), privKeyPkcs1, \"SHA256\")"),
        // The eight cases of the marker-and-count FIX round on the verify
        // side: the same marker rule, end-marker rule and encrypted count
        // over a chained signature made under the canonical private key, so
        // the accepted layouts answer 1 and the refused ones 0 - the pin's
        // own answers, measured on .NET 10.0.15 with the probe
        // docs/found/Q344.md names.
        ("verify_prefixed_marker", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), \"key: \" + pubKey, \"SHA256\")"),
        ("verify_cr_before_marker", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), llChar(13) + pubKey, \"SHA256\")"),
        ("verify_glued_before_marker", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), \"key:\" + pubKey, \"SHA256\")"),
        ("verify_glued_after_end", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), pubKeyTight + \"|v2\", \"SHA256\")"),
        ("verify_glued_one_after_end", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), pubKeyTight + \"|\", \"SHA256\")"),
        ("verify_glued_block_then_valid", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), pubKeyTight + \"|v2\\n\" + pubKey, \"SHA256\")"),
        ("verify_encrypted_plus_key", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), encryptedPem + privKey, \"SHA256\")"),
        ("verify_key_plus_encrypted", "llVerifyRSA(data, llSignRSA(data, privKey, \"SHA256\"), privKey + encryptedPem, \"SHA256\")"),
        ("linear2srgb_zero", "V(llLinear2sRGB(<0.0,0.0,0.0>))"),
        ("linear2srgb_one", "V(llLinear2sRGB(<1.0,1.0,1.0>))"),
        ("linear2srgb_at_threshold", "V(llLinear2sRGB(<0.0031308,0.0031308,0.0031308>))"),
        ("linear2srgb_below_threshold", "V(llLinear2sRGB(<0.0031307,0.003,0.0>))"),
        ("linear2srgb_just_over_threshold", "V(llLinear2sRGB(<0.00313085,0.0031308,0.0031307>))"),
        ("linear2srgb_mid", "V(llLinear2sRGB(<0.5,0.25,0.1>))"),
        ("linear2srgb_under_zero", "V(llLinear2sRGB(<-0.5,-0.0031308,-1.0>))"),
        ("linear2srgb_over_one", "V(llLinear2sRGB(<1.5,2.0,1.0000001>))"),
        ("linear2srgb_neg_zero", "V(llLinear2sRGB(<-0.0,0.0,0.5>))"),
        ("linear2srgb_neg_zero_runtime", "V(llLinear2sRGB(<-1.0 * llSqrt(0.0),0.0,0.5>))"),
        ("linear2srgb_nan", "V(llLinear2sRGB(<llSqrt(-1.0),0.5,0.25>))"),
        ("linear2srgb_large", "V(llLinear2sRGB(<1.0e30,0.0,-1.0e30>))"),
        ("llsrgb2linear_zero", "V(llsRGB2Linear(<0.0,0.0,0.0>))"),
        ("llsrgb2linear_one", "V(llsRGB2Linear(<1.0,1.0,1.0>))"),
        ("llsrgb2linear_at_threshold", "V(llsRGB2Linear(<0.04045,0.04045,0.04045>))"),
        ("llsrgb2linear_below_threshold", "V(llsRGB2Linear(<0.04044,0.02,0.0>))"),
        ("llsrgb2linear_just_over_threshold", "V(llsRGB2Linear(<0.040455,0.04045,0.04044>))"),
        ("llsrgb2linear_mid", "V(llsRGB2Linear(<0.5,0.25,0.1>))"),
        ("llsrgb2linear_under_zero", "V(llsRGB2Linear(<-0.5,-0.04045,-1.0>))"),
        ("llsrgb2linear_over_one", "V(llsRGB2Linear(<1.5,2.0,1.0000001>))"),
        ("llsrgb2linear_nan", "V(llsRGB2Linear(<llSqrt(-1.0),0.5,0.25>))"),
        ("roundtrip_linear_srgb", "V(llLinear2sRGB(llsRGB2Linear(<0.5,0.25,0.75>)))"),
        ("roundtrip_srgb_linear", "V(llsRGB2Linear(llLinear2sRGB(<0.5,0.25,0.75>)))"),
        ("temp_999", "V(osTemperature2sRGB(999.0))"),
        ("temp_1000", "V(osTemperature2sRGB(1000.0))"),
        ("temp_1001", "V(osTemperature2sRGB(1001.0))"),
        ("temp_1900", "V(osTemperature2sRGB(1900.0))"),
        ("temp_2000", "V(osTemperature2sRGB(2000.0))"),
        ("temp_6599", "V(osTemperature2sRGB(6599.0))"),
        ("temp_6600", "V(osTemperature2sRGB(6600.0))"),
        ("temp_20000", "V(osTemperature2sRGB(20000.0))"),
        ("temp_40000", "V(osTemperature2sRGB(40000.0))"),
        ("temp_40001", "V(osTemperature2sRGB(40001.0))"),
        ("temp_nan", "V(osTemperature2sRGB(llSqrt(-1.0)))"),
        ("colorconvert_0_1", "V(iwColorConvert(<0.2,0.4,0.6>, 0, 1))"),
        ("colorconvert_0_2", "V(iwColorConvert(<0.2,0.4,0.6>, 0, 2))"),
        ("colorconvert_1_0", "V(iwColorConvert(<0.2,0.4,0.6>, 1, 0))"),
        ("colorconvert_2_0", "V(iwColorConvert(<0.2,0.4,0.6>, 2, 0))"),
        ("colorconvert_1_2", "V(iwColorConvert(<0.2,0.4,0.6>, 1, 2))"),
        ("colorconvert_2_1", "V(iwColorConvert(<0.2,0.4,0.6>, 2, 1))"),
        ("colorconvert_0_0", "V(iwColorConvert(<0.2,0.4,0.6>, 0, 0))"),
        ("colorconvert_1_1", "V(iwColorConvert(<0.2,0.4,0.6>, 1, 1))"),
        ("colorconvert_2_2", "V(iwColorConvert(<0.2,0.4,0.6>, 2, 2))"),
        ("colorconvert_3_3", "V(iwColorConvert(<0.2,0.4,0.6>, 3, 3))"),
        ("colorconvert_5_1", "V(iwColorConvert(<0.2,0.4,0.6>, 5, 1))"),
        ("colorconvert_neg1_2", "V(iwColorConvert(<0.2,0.4,0.6>, -1, 2))"),
        // The two the colour sub-round of 11 December added over the pin's
        // final return (`LSLSystemAPI.cs` 18255): a target outside 1 and 2
        // answers what the source conversion left, and the recorded cases
        // pinned that return only at target 0 until now. `1 to 5` is a known
        // source converted out with nothing converted in; `3 to 5` is both
        // spaces unknown, so the pin answers the input itself. A port that
        // treats 0 as the only target outside 1 and 2 - refusing, zeroing or
        // converting any other - answers something this recording did not
        // carry.
        ("colorconvert_1_5", "V(iwColorConvert(<0.2,0.4,0.6>, 1, 5))"),
        ("colorconvert_3_5", "V(iwColorConvert(<0.2,0.4,0.6>, 3, 5))"),
        ("colorconvert_grey", "V(iwColorConvert(<0.5,0.5,0.5>, 0, 1))"),
        ("colorconvert_grey_hsv", "V(iwColorConvert(<0.5,0.5,0.5>, 0, 2))"),
        ("colorconvert_hsv_s_zero", "V(iwColorConvert(<0.3,0.0,0.7>, 2, 0))"),
        ("colorconvert_hsl_s_zero", "V(iwColorConvert(<0.3,0.0,0.7>, 1, 0))"),
        ("colorconvert_negative_max", "V(iwColorConvert(<-0.2,-0.4,-0.6>, 0, 1))"),
        ("colorconvert_zero_max", "V(iwColorConvert(<0.0,0.0,-1.0>, 0, 1))"),
        ("colorconvert_hue_wrap", "V(iwColorConvert(<1.2,0.5,0.5>, 1, 0))"),
        ("colorconvert_hue_six", "V(iwColorConvert(<1.0,0.5,0.5>, 2, 0))"),
        ("colorconvert_nan", "V(iwColorConvert(<llSqrt(-1.0),0.4,0.6>, 0, 1))"),
        ("colorconvert_roundtrip", "V(iwColorConvert(iwColorConvert(<0.2,0.4,0.6>, 0, 1), 1, 0))"),
        ("colorconvert_hsv_i0", "V(iwColorConvert(<0.05,0.6,0.8>, 2, 0))"),
        ("colorconvert_hsv_i2", "V(iwColorConvert(<0.35,0.6,0.8>, 2, 0))"),
        ("colorconvert_hsv_i3", "V(iwColorConvert(<0.55,0.6,0.8>, 2, 0))"),
        ("colorconvert_hsv_i4", "V(iwColorConvert(<0.75,0.6,0.8>, 2, 0))"),
        ("colorconvert_hsv_i5", "V(iwColorConvert(<0.9,0.6,0.8>, 2, 0))"),
        ("colorconvert_hsv_over", "V(iwColorConvert(<1.2,0.6,0.8>, 2, 0))"),
        ("colorconvert_hsv_huge", "V(iwColorConvert(<4.0e8,0.6,0.8>, 2, 0))"),
        ("colorconvert_hsv_huge_neg", "V(iwColorConvert(<-4.0e8,0.6,0.8>, 2, 0))"),
        ("colorconvert_hsv_neg", "V(iwColorConvert(<-0.1,0.6,0.8>, 2, 0))"),
        ("colorconvert_hsv_nan", "V(iwColorConvert(<llSqrt(-1.0),0.6,0.8>, 2, 0))"),
        ("colorconvert_gmax_hsv", "V(iwColorConvert(<0.4,0.6,0.2>, 0, 2))"),
        ("colorconvert_gmax_hsl", "V(iwColorConvert(<0.4,0.6,0.2>, 0, 1))"),
        ("name_red", "V(iwNameToColor(\"Red\"))"),
        ("name_red_lower", "V(iwNameToColor(\"red\"))"),
        ("name_red_upper", "V(iwNameToColor(\"RED\"))"),
        ("name_mixed_case", "V(iwNameToColor(\"aLiCeBlUe\"))"),
        ("name_unknown", "V(iwNameToColor(\"NotAColour\"))"),
        ("name_empty", "V(iwNameToColor(\"\"))"),
        ("name_spaces_only", "V(iwNameToColor(\"   \"))"),
        ("name_white_smoke", "V(iwNameToColor(\"White Smoke\"))"),
        ("name_white_smoke_lower", "V(iwNameToColor(\"white smoke\"))"),
        ("name_inner_space", "V(iwNameToColor(\"Re d\"))"),
        ("name_padded", "V(iwNameToColor(\"  Red  \"))"),
        ("name_tab", "V(iwNameToColor(\"Red\" + llChar(9)))"),
        ("name_transparent", "V(iwNameToColor(\"Transparent\"))"),
        ("name_grey", "V(iwNameToColor(\"Grey\"))"),
        ("name_dark_grey", "V(iwNameToColor(\"Dark Grey\"))"),
        ("name_gray", "V(iwNameToColor(\"Gray\"))"),
        ("name_gray_lower", "V(iwNameToColor(\"gray\"))"),
        ("name_graytext", "V(iwNameToColor(\"Gray Text\"))"),
        ("name_dotnetgray", "V(iwNameToColor(\"Dot Net Gray\"))"),
        ("name_last_entry", "V(iwNameToColor(\"RebeccaPurple\"))"),
        ("name_first_entry", "V(iwNameToColor(\"ActiveBorder\"))"),
        ("name_controllightlight", "V(iwNameToColor(\"ControlLightLight\"))"),
        ("name_inactivecaption", "V(iwNameToColor(\"InactiveCaption\"))"),
        ("name_windowframe", "V(iwNameToColor(\"WindowFrame\"))"),
        ("name_beige", "V(iwNameToColor(\"Beige\"))"),
        ("name_cadetblue", "V(iwNameToColor(\"CadetBlue\"))"),
        ("name_darkblue", "V(iwNameToColor(\"DarkBlue\"))"),
        ("name_darkorange", "V(iwNameToColor(\"DarkOrange\"))"),
        ("name_darkviolet", "V(iwNameToColor(\"DarkViolet\"))"),
        ("name_fuchsia", "V(iwNameToColor(\"Fuchsia\"))"),
        ("name_honeydew", "V(iwNameToColor(\"Honeydew\"))"),
        ("name_lawngreen", "V(iwNameToColor(\"LawnGreen\"))"),
        ("name_lightpink", "V(iwNameToColor(\"LightPink\"))"),
        ("name_limegreen", "V(iwNameToColor(\"LimeGreen\"))"),
        ("name_mediumseagreen", "V(iwNameToColor(\"MediumSeaGreen\"))"),
        ("name_moccasin", "V(iwNameToColor(\"Moccasin\"))"),
        ("name_orchid", "V(iwNameToColor(\"Orchid\"))"),
        ("name_pink", "V(iwNameToColor(\"Pink\"))"),
        ("name_salmon", "V(iwNameToColor(\"Salmon\"))"),
        ("name_slategray", "V(iwNameToColor(\"SlateGray\"))"),
        ("name_turquoise", "V(iwNameToColor(\"Turquoise\"))"),
        ("name_buttonhighlight", "V(iwNameToColor(\"ButtonHighlight\"))"),
        // The two code points whose invariant case fold is an ASCII letter and which
        // the pin's lookup does not fold, so both answer the unknown-name vector.
        // `Color.FromName` and `StringComparison.OrdinalIgnoreCase` agree on every
        // substitution measured, and a scan of all 1,112,064 code points finds
        // exactly these two folding to a letter without resolving: U+017F
        // upper-cases to S and U+212A lower-cases to k. A port that folded Unicode
        // case instead of ASCII answers Sienna and Khaki here and nothing else in
        // the row would notice, so this pair is what tells the two apart. llChar
        // builds each at run time so the generated script stays ASCII; 383 is
        // U+017F and 8490 is U+212A.
        ("name_long_s_sienna", "V(iwNameToColor(llChar(383) + \"ienna\"))"),
        ("name_kelvin_khaki", "V(iwNameToColor(llChar(8490) + \"haki\"))"),
        // The 27 system-colour entries the ninth self-review round of 11 December
        // measured the recording never reached: every one is a `KnownColor` the
        // pin's `Color.FromName` resolves (LSLSystemAPI.cs 18257-18262) and the
        // port's 175-row table carries, but no earlier case named one, so the
        // replay could not catch an edit to any of them. The table was re-measured
        // entry for entry against .NET 10.0.15 the same day - 175 rows, 0
        // mismatches - and the finding's disputed entry, `ActiveCaptionText`, is a
        // real `KnownColor` at 255, 255, 255, white like the caption text Windows
        // paints on it; the 27 answer as the pin answers them. Appended after the
        // earlier 182 cases so no recorded answer moves position. The 119
        // unreached X11-style names stay covered by that entry-for-entry
        // measurement and not by the recording.
        ("name_activecaption", "V(iwNameToColor(\"ActiveCaption\"))"),
        ("name_activecaptiontext", "V(iwNameToColor(\"ActiveCaptionText\"))"),
        ("name_appworkspace", "V(iwNameToColor(\"AppWorkspace\"))"),
        ("name_control", "V(iwNameToColor(\"Control\"))"),
        ("name_controldark", "V(iwNameToColor(\"ControlDark\"))"),
        ("name_controldarkdark", "V(iwNameToColor(\"ControlDarkDark\"))"),
        ("name_controllight", "V(iwNameToColor(\"ControlLight\"))"),
        ("name_controltext", "V(iwNameToColor(\"ControlText\"))"),
        ("name_desktop", "V(iwNameToColor(\"Desktop\"))"),
        ("name_highlight", "V(iwNameToColor(\"Highlight\"))"),
        ("name_highlighttext", "V(iwNameToColor(\"HighlightText\"))"),
        ("name_hottrack", "V(iwNameToColor(\"HotTrack\"))"),
        ("name_inactiveborder", "V(iwNameToColor(\"InactiveBorder\"))"),
        ("name_inactivecaptiontext", "V(iwNameToColor(\"InactiveCaptionText\"))"),
        ("name_info", "V(iwNameToColor(\"Info\"))"),
        ("name_infotext", "V(iwNameToColor(\"InfoText\"))"),
        ("name_menu", "V(iwNameToColor(\"Menu\"))"),
        ("name_menutext", "V(iwNameToColor(\"MenuText\"))"),
        ("name_scrollbar", "V(iwNameToColor(\"ScrollBar\"))"),
        ("name_window", "V(iwNameToColor(\"Window\"))"),
        ("name_windowtext", "V(iwNameToColor(\"WindowText\"))"),
        ("name_buttonface", "V(iwNameToColor(\"ButtonFace\"))"),
        ("name_buttonshadow", "V(iwNameToColor(\"ButtonShadow\"))"),
        ("name_gradientactivecaption", "V(iwNameToColor(\"GradientActiveCaption\"))"),
        ("name_gradientinactivecaption", "V(iwNameToColor(\"GradientInactiveCaption\"))"),
        ("name_menubar", "V(iwNameToColor(\"MenuBar\"))"),
        ("name_menuhighlight", "V(iwNameToColor(\"MenuHighlight\"))"),
    };

    /// <summary>
    /// The script: the exact float text of the vector run, then the prelude, then one
    /// `llSay` per case in list order.
    /// </summary>
    private static string RsaColourScript()
    {
        var sb = new StringBuilder(ExactText);
        sb.Append("default\n{\n    state_entry()\n    {\n");
        sb.Append(RsaColourPrelude());
        foreach (var (name, expr) in RsaColourCases)
        {
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + (string)(").Append(expr).Append("));\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }
}

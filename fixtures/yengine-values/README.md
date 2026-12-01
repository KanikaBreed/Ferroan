# YEngine MigrateOut values

`cases.json` holds the bytes `SendArrays` wrote and the text of the eleven values `RecvObjValue` read back. `digest.json` is the SHA-256 of those texts, in case order, with each text's trailing newline left in place. .NET 10.0.14 produced both files. The pin is Tranquillity Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`.

`shared` puts one string and one list into the list array, the object array and the string array. The second sight of each is `(ref N)`. The list also holds an `LSLInteger`, an `LSLString`, a vector, a rotation and null. The float array includes `0`, `-0`, a finite value, `NaN` and both infinities. `empty-int-array` is a zero-length `int[]`, which comes back as null, beside a one-element string array. `self-array` is an `object[]` whose only element is that array. `self-list` is a list whose only element is that list, which comes back null because the list placeholder is filled after the elements. `escapes` is a string with a quote, a backslash and a newline.

`XMR_Array`, delegates, script-defined objects and the legacy formatter tags are not in this corpus. The XML wrapper and the stack frames are not either.

Regenerate from this repository with the build in [tools/yengine-values-oracle](../../tools/yengine-values-oracle/README.md), then run the program on this directory. `cargo test -p ferroan-scripting` checks the committed bytes and text. The oracle is not part of `cargo xtask check`.

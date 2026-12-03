// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The pin files name these types. The oracle compiles those files and does not
// copy them. These stubs exist so that compile does not pull the rest of the tree.

namespace OpenMetaverse
{
    public struct UUID
    {
        public UUID(string text) { }
    }
}

namespace OpenSim.Framework
{
    public static class osUTF8
    {
        public static byte[] GetASCIIBytes(string text)
        {
            return System.Text.Encoding.ASCII.GetBytes(text ?? "");
        }
    }
}

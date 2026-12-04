// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The revisions the oracles that compile this file require. They are read
// from the table in docs/REFERENCES.md, so a pin move changes one file and the
// generators follow it. The repository is found by walking up from the build
// output, which every oracle puts under the repository's .scratch directory.

using System.Text;

static class ReferencePins
{
    /// <summary>The revision in the REFERENCES.md row whose checkout cell is
    /// exactly <paramref name="checkout"/>, as a 40-digit lowercase hex
    /// string. Throws when the file, the row or a well-formed revision is
    /// missing.</summary>
    public static string Revision(string checkout)
    {
        string path = ReferencesFile();
        string cell = "`" + checkout + "`";
        string found = null;
        foreach (string line in File.ReadAllLines(path, Encoding.UTF8))
        {
            if (!line.StartsWith("|", StringComparison.Ordinal))
                continue;
            string[] cells = line.Split('|');
            // "| checkout | repository | revision | licence | use |" splits
            // into an empty first cell, then the five columns.
            if (cells.Length < 5 || cells[1].Trim() != cell)
                continue;
            if (found != null)
                throw new InvalidOperationException("REFERENCES.md has two " + cell + " rows");
            found = cells[3].Trim().Trim('`');
        }
        if (found == null)
            throw new InvalidOperationException("REFERENCES.md has no " + cell + " row");
        if (found.Length != 40 || !found.All(c => c is >= '0' and <= '9' or >= 'a' and <= 'f'))
            throw new InvalidOperationException("REFERENCES.md " + cell + " revision is not a commit id: " + found);
        return found;
    }

    static string ReferencesFile()
    {
        for (var dir = new DirectoryInfo(AppContext.BaseDirectory); dir != null; dir = dir.Parent)
        {
            string candidate = Path.Combine(dir.FullName, "docs", "REFERENCES.md");
            if (File.Exists(candidate) && File.Exists(Path.Combine(dir.FullName, "Cargo.toml")))
                return candidate;
        }
        throw new InvalidOperationException("no docs/REFERENCES.md above " + AppContext.BaseDirectory);
    }
}

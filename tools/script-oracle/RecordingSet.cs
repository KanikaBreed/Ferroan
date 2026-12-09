// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

namespace Ferroan.ScriptOracle;

/// <summary>
/// One recording set of the script oracle: one run on the pin's engine and the files it writes. A row adds a set by
/// adding one file under Sets/ with a subclass of this; nothing lists the sets. The tool finds every concrete
/// subclass in this assembly (<see cref="Discover"/>), runs them in ordinal order of <see cref="Name"/>, and writes
/// <c>&lt;Name&gt;.txt</c>, the <see cref="Inputs"/>, and <c>&lt;Name&gt;.sha256</c> (the SHA-256 of
/// <c>&lt;Name&gt;.txt</c>, lowercase hex and a newline). Every run builds its own harness; a set must not rely on
/// another set having run before it.
/// </summary>
internal abstract class RecordingSet
{
    /// <summary>The file stem of the recording: lowercase letters, digits and hyphens.</summary>
    public abstract string Name { get; }

    /// <summary>Runs the set on the pin's engine and returns the recording's text.</summary>
    public abstract string Record(string revision, bool yengine);

    /// <summary>The other files the set writes beside its recording (its script, a case list), by file name.</summary>
    public virtual IEnumerable<(string Name, string Text)> Inputs => Array.Empty<(string, string)>();

    /// <summary>Every recording set in this assembly, in ordinal order of name. Two sets with one name fail.</summary>
    public static List<RecordingSet> Discover()
    {
        List<RecordingSet> sets = typeof(RecordingSet).Assembly.GetTypes()
            .Where(t => t.IsClass && !t.IsAbstract && typeof(RecordingSet).IsAssignableFrom(t))
            .Select(Construct)
            .OrderBy(s => s.Name, StringComparer.Ordinal)
            .ToList();
        for (int i = 0; i < sets.Count; i++)
        {
            if (!IsStem(sets[i].Name))
                throw new InvalidOperationException($"recording set {sets[i].GetType().Name} has the name '{sets[i].Name}'");
            if (i > 0 && sets[i].Name == sets[i - 1].Name)
                throw new InvalidOperationException($"two recording sets are named '{sets[i].Name}'");
        }
        if (sets.Count == 0) throw new InvalidOperationException("no recording sets were found");
        return sets;
    }

    /// <summary>
    /// One set's instance. A set with no parameterless constructor cannot be
    /// created, and <see cref="Activator.CreateInstance(Type, bool)"/> reports
    /// that as a <see cref="MissingMethodException"/> naming the constructor it
    /// looked for; this names the set instead, for the row author who adds it.
    /// </summary>
    private static RecordingSet Construct(Type type)
    {
        try
        {
            return (RecordingSet)Activator.CreateInstance(type, nonPublic: true)!;
        }
        catch (MissingMethodException)
        {
            throw new InvalidOperationException(
                $"recording set {type.Name} needs a parameterless constructor");
        }
    }

    /// <summary>Whether a file name a set writes is a stem, a dot, and a lowercase extension.</summary>
    public static bool IsFileName(string name)
    {
        int dot = name.LastIndexOf('.');
        return dot > 0 && IsStem(name[..dot]) && name.Length - dot - 1 is > 0 and <= 8
            && name[(dot + 1)..].All(c => c is >= 'a' and <= 'z' || c is >= '0' and <= '9');
    }

    private static bool IsStem(string stem)
        => stem.Length is > 0 and <= 64 && stem.All(c => c is >= 'a' and <= 'z' || c is >= '0' and <= '9' || c == '-');
}

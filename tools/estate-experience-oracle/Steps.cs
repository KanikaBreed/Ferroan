// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

// One HTTP exchange per step. The reply is kept as hex so the bytes are exact.
sealed class Steps : IDisposable
{
    readonly HttpClient m_client = new(new SocketsHttpHandler { UseProxy = false }) { Timeout = TimeSpan.FromSeconds(20) };
    readonly uint m_port;
    public readonly List<JsonObject> All = new();

    public Steps(uint port)
    {
        m_port = port;
    }

    public void Send(string label, string method, string target, string body = null, bool shard = false)
    {
        using var request = new HttpRequestMessage(new HttpMethod(method), "http://127.0.0.1:" + m_port + target);
        if (body != null)
            request.Content = new StringContent(body, Encoding.UTF8, "application/x-www-form-urlencoded");
        if (shard)
            request.Headers.TryAddWithoutValidation("X-SecondLife-Shard", "fixture");
        using var response = m_client.Send(request);
        byte[] reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
        All.Add(new JsonObject
        {
            ["label"] = label,
            ["method"] = method,
            ["target"] = target,
            ["body"] = body,
            ["shard"] = shard,
            ["status"] = (int)response.StatusCode,
            ["contentType"] = response.Content.Headers.ContentType?.ToString() ?? "",
            ["reply"] = Convert.ToHexStringLower(reply),
        });
    }

    public static int Finish(string action, string path, string label, object document, int count, string backend)
    {
        var json = JsonSerializer.Serialize(document, new JsonSerializerOptions { WriteIndented = true })
            .ReplaceLineEndings("\n") + "\n";
        if (action == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else if (File.ReadAllText(path).ReplaceLineEndings("\n") != json)
            throw new InvalidOperationException(label + " HTTP observations differ on " + backend);
        Console.WriteLine(label + ": " + count + " steps match on " + backend);
        return 0;
    }

    public static string Scrub(string text)
    {
        var lower = text.ToLowerInvariant();
        int at = lower.IndexOf("password", StringComparison.Ordinal);
        return at < 0 ? text : text[..at] + "password=redacted";
    }

    public void Dispose() => m_client.Dispose();
}

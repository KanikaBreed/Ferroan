// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using MimeKit;
using OpenMetaverse;

if (args.Length < 3)
{
    Console.Error.WriteLine("usage: EmailOracle cases.json digest.json literals.json");
    return 1;
}

string description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.14", StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description);
    return 1;
}

CultureInfo culture = CultureInfo.GetCultureInfo("en-US");
CultureInfo.CurrentCulture = culture;
CultureInfo.CurrentUICulture = culture;

JsonDocument document;
try
{
    document = JsonDocument.Parse(File.ReadAllText(args[0]));
}
catch (Exception ex)
{
    Console.Error.WriteLine(ex.Message);
    return 1;
}

if (document.RootElement.ValueKind != JsonValueKind.Array || document.RootElement.GetArrayLength() == 0)
{
    Console.Error.WriteLine("no cases");
    return 1;
}

var canonical = new StringBuilder();
var lines = new List<(string Id, string Line)>();
foreach (JsonElement item in document.RootElement.EnumerateArray())
{
    string id = item.GetProperty("id").GetString();
    string line;
    try
    {
        line = World.Run(item);
    }
    catch (Exception ex)
    {
        Console.Error.WriteLine(id + ": " + ex.Message);
        return 1;
    }
    lines.Add((id, line));
    canonical.Append(line);
    canonical.Append('\n');
}

string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
var digestJson = new Dictionary<string, object>
{
    ["runtime"] = "10.0.14",
    ["pin"] = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
    ["culture"] = "en-US",
    ["mimekit"] = "4.18.2",
    ["cases"] = lines.Count,
    ["digest"] = digest,
};
var literalIds = new HashSet<string>
{
    "mailboxes", "local-queue", "bad-consumes", "owner-cap", "braced-uuid", "smtp-forward",
    "smtp-back", "queue-full", "precedence", "expire", "smtp-from", "rate-bits",
    "emoji-size",
};
var literalCases = new List<object>();
foreach ((string Id, string Line) row in lines)
{
    if (literalIds.Contains(row.Id))
        literalCases.Add(new Dictionary<string, string> { ["id"] = row.Id, ["line"] = row.Line });
}
var literalJson = new Dictionary<string, object> { ["cases"] = literalCases };
var options = new JsonSerializerOptions { WriteIndented = true };
File.WriteAllText(args[1], JsonSerializer.Serialize(digestJson, options) + "\n");
File.WriteAllText(args[2], JsonSerializer.Serialize(literalJson, options) + "\n");
Console.WriteLine(digest);
Console.WriteLine("cases " + lines.Count);
return 0;

static class World
{
    const int ThrottleCap = 4096;

    sealed class Bucket
    {
        public double Last;
        public double Count;
    }

    sealed class Mail
    {
        public string Time;
        public string Sender;
        public string Subject;
        public string Message;
        public int NumLeft;
    }

    sealed class Module
    {
        public bool Enabled;
        public string Host;
        public string Inter;
        public bool CheckSpec;
        public bool External;
        public bool SmtpOn;
        public double OwnerCap;
        public double OwnerRate;
        public double PrimCap;
        public double PrimRate;
        public double SmtpCap;
        public double SmtpRate;
        public double SmtpAddrCap;
        public double SmtpAddrRate;
        public int MaxSize;
        public int MaxQueue;
        public double Timeout;
        public MailboxAddress From;
        public Dictionary<UUID, List<Mail>> Queues = new Dictionary<UUID, List<Mail>>();
        public Dictionary<UUID, double> LastGet = new Dictionary<UUID, double>();
        public Dictionary<UUID, Bucket> Owners = new Dictionary<UUID, Bucket>();
        public Dictionary<string, Bucket> Prims = new Dictionary<string, Bucket>();
        public Dictionary<string, Bucket> SmtpAddrs = new Dictionary<string, Bucket>();
        public double NextQueues;
        public double NextOwners;
        public double NextPrims;
        public double NextSmtp;
        public double SmtpLast;
        public double SmtpCount;
        public string SentFrom = "-";
        public string SentTo = "-";
        public string SentAddr = "-";
        public string SentSubject = "-";
        public string SentBody = "-";
        public string SentTask = "-";
        public string SentOwner = "-";
    }

    public static string Run(JsonElement item)
    {
        Module module = Build(item);
        var parts = new List<string>();
        foreach (JsonElement step in item.GetProperty("steps").EnumerateArray())
        {
            string op = step.GetProperty("op").GetString();
            parts.Add(op switch
            {
                "mbox" => Mbox(step, false),
                "strict" => Mbox(step, true),
                "add" => Add(module, step),
                "remove" => Remove(module, step),
                "ins" => Insert(module, step),
                "send" => Send(module, step),
                "next" => Next(module, step),
                _ => throw new InvalidOperationException("op " + op),
            });
        }
        return item.GetProperty("id").GetString() + " | " + string.Join(" | ", parts);
    }

    static Module Build(JsonElement item)
    {
        string fromText = S(item, "smtp_from", "");
        MailboxAddress from = null;
        if (fromText.Length > 0)
        {
            var options = new ParserOptions { AllowAddressesWithoutDomain = false };
            if (!MailboxAddress.TryParse(options, fromText, out from))
                throw new InvalidOperationException("smtp from");
        }
        int maxSize = I(item, "max_size", 4096);
        if (maxSize < 256 || maxSize > 1000000)
            maxSize = 4096;
        int owner = I(item, "owner_per_hour", 500);
        int prim = I(item, "prim_per_hour", 50);
        int perDay = I(item, "smtp_per_day", 100);
        int smtpCap = I(item, "smtp_addr_per_hour", 50);
        int smtpRate = I(item, "smtp_rate_per_hour", 50);
        double start = D(item, "start", 1000);
        double timeout = D(item, "timeout", 1800);
        string inter = S(item, "inter", "lsl.opensim.local");
        return new Module
        {
            Enabled = B(item, "enabled", true),
            Host = S(item, "host", "example.test"),
            Inter = inter,
            CheckSpec = inter != "lsl.secondlife.com",
            External = B(item, "external", true),
            SmtpOn = B(item, "smtp", true),
            OwnerCap = owner,
            OwnerRate = owner / 3600.0,
            PrimCap = prim,
            PrimRate = prim / 3600.0,
            SmtpCap = perDay,
            SmtpRate = perDay / 86400.0,
            SmtpAddrCap = smtpCap,
            SmtpAddrRate = smtpRate / 3600.0,
            MaxSize = maxSize,
            MaxQueue = I(item, "queue", 50),
            Timeout = timeout,
            From = from,
            NextQueues = start + timeout,
            NextOwners = start + 3600,
            NextPrims = start + 3600,
            NextSmtp = start + 3600,
            SmtpLast = start,
            SmtpCount = perDay,
        };
    }

    static string Mbox(JsonElement step, bool strict)
    {
        // SendEmail trims. SMTP_SERVER_FROM is parsed without a trim.
        string address = S(step, "address", "");
        if (!strict)
            address = address.Trim();
        MailboxAddress box;
        bool ok = strict
            ? MailboxAddress.TryParse(new ParserOptions { AllowAddressesWithoutDomain = false }, address, out box)
            : MailboxAddress.TryParse(address, out box);
        if (!ok)
            return (strict ? "strict" : "mbox") + " bad text=- addr=-";
        return (strict ? "strict" : "mbox") + " ok text=" + Esc(box.ToString()) + " addr=" + Esc(box.Address);
    }

    static string Add(Module module, JsonElement step)
    {
        UUID id = Id(step, "object");
        if (module.Enabled && !module.Queues.ContainsKey(id))
        {
            if (module.Queues.Count >= 100000)
                throw new InvalidOperationException("mailboxes");
            module.Queues[id] = null;
        }
        return "add " + id.ToString() + " queue=" + Queue(module, id);
    }

    static string Remove(Module module, JsonElement step)
    {
        UUID id = Id(step, "object");
        if (module.Enabled)
        {
            module.LastGet.Remove(id);
            module.Queues.Remove(id);
        }
        return "remove " + id.ToString() + " queue=" + Queue(module, id) + " last=" + Yes(module.LastGet.ContainsKey(id));
    }

    static string Insert(Module module, JsonElement step)
    {
        UUID id = Id(step, "object");
        double now = D(step, "now", 1000);
        bool stored = false;
        if (module.Queues.TryGetValue(id, out List<Mail> list))
        {
            var mail = new Mail
            {
                Time = S(step, "time", "1"),
                Sender = S(step, "sender", ""),
                Subject = S(step, "subject", ""),
                Message = S(step, "message", ""),
                NumLeft = 0,
            };
            if (list == null)
            {
                module.Queues[id] = new List<Mail> { mail };
                stored = true;
            }
            else if (list.Count >= module.MaxQueue)
            {
                stored = false;
            }
            else
            {
                list.Add(mail);
                stored = true;
            }
            if (stored)
                module.LastGet[id] = now + module.Timeout;
        }
        return "ins queue=" + Queue(module, id) + " last=" + Yes(module.LastGet.ContainsKey(id)) + " stored=" + Yes(stored);
    }

    static string Send(Module module, JsonElement step)
    {
        string raw = S(step, "address", "");
        string address = raw.Trim();
        UUID owner = Id(step, "owner");
        double now = D(step, "now", 1000);
        module.SentFrom = "-";
        module.SentTo = "-";
        module.SentAddr = "-";
        module.SentSubject = "-";
        module.SentBody = "-";
        module.SentTask = "-";
        module.SentOwner = "-";
        string code;
        if (address.Length == 0)
            code = "empty";
        else if (address.Length > 320)
            code = "long";
        else if (!Take(module.Owners, owner, now, module.OwnerRate, module.OwnerCap))
            code = "owner";
        else if (!MailboxAddress.TryParse(address, out MailboxAddress mailTo))
            code = "mailbox";
        else if (S(step, "subject", "s").Length + S(step, "body", "b").Length > module.MaxSize)
            code = "size";
        else if (!B(step, "present", true))
            code = "noprim";
        else
            code = Deliver(module, step, address, mailTo, now);
        return "send " + code
            + " owner=" + BucketBits(module.Owners, owner)
            + " smtp=" + Bits(module.SmtpCount)
            + " prim=" + TextBits(module.Prims, address.ToLower())
            + " sat=" + TextBits(module.SmtpAddrs, address.ToLower())
            + " from=" + module.SentFrom
            + " to=" + module.SentTo
            + " addr=" + module.SentAddr
            + " subject=" + module.SentSubject
            + " body=" + module.SentBody
            + " task=" + module.SentTask
            + " xowner=" + module.SentOwner
            + " queue=" + DestQueue(module, address);
    }

    static string Deliver(Module module, JsonElement step, string address, MailboxAddress mailTo, double now)
    {
        string lower = address.ToLower();
        string subject = S(step, "subject", "s");
        string body = S(step, "body", "b");
        if (!Inter(module, address))
        {
            if (!module.SmtpOn)
                return "smtpoff";
            module.SmtpCount += (module.SmtpLast - now) * module.SmtpRate;
            module.SmtpLast = now;
            if (module.SmtpCount > module.SmtpCap)
                module.SmtpCount = module.SmtpCap;
            else if (module.SmtpCount <= 0)
                return "smtpday";
            module.SmtpCount -= 1;
            if (!Take(module.SmtpAddrs, lower, now, module.SmtpAddrRate, module.SmtpAddrCap))
                return "smtpaddr";
            UUID objectId = Id(step, "object");
            UUID owner = Id(step, "owner");
            string objectText = objectId.ToString();
            try
            {
                var message = new MimeMessage();
                if (module.From != null)
                {
                    message.From.Add(module.From);
                    message.Subject = "(OSObj" + objectText + ") " + subject;
                }
                else
                {
                    message.From.Add(MailboxAddress.Parse(objectText + "@" + module.Host));
                    message.Subject = subject;
                }
                message.To.Add(mailTo);
                message.Headers["X-Owner-ID"] = owner.ToString();
                message.Headers["X-Task-ID"] = objectText;
                message.Body = new TextPart("plain")
                {
                    Text = "Object-Name: " + S(step, "name", "Box")
                        + "\nRegion: " + S(step, "region", "Here (256, 256)")
                        + "\nLocal-Position: " + S(step, "position", "(1, 2, 3)")
                        + "\n\n" + body,
                };
                module.SentFrom = Esc(message.From.ToString());
                module.SentTo = Esc(message.To.ToString());
                module.SentAddr = Esc(mailTo.Address);
                module.SentSubject = Esc(message.Subject);
                module.SentBody = Esc(((TextPart)message.Body).Text);
                module.SentTask = Esc(message.Headers["X-Task-ID"]);
                module.SentOwner = Esc(message.Headers["X-Owner-ID"]);
            }
            catch (Exception)
            {
                return "smtpfail";
            }
            return "smtp";
        }
        if (!Take(module.Prims, lower, now, module.PrimRate, module.PrimCap))
            return "prim";
        int at = address.IndexOf('@');
        if (at < 0)
            return "noat";
        if (!UUID.TryParse(address.Substring(0, at), out UUID toId))
            return "nouuid";
        var mail = new Mail
        {
            Time = I64(step, "unix", 1700000000).ToString(CultureInfo.InvariantCulture),
            Subject = subject,
            Sender = Id(step, "object").ToString() + "@" + module.Inter,
            Message = "Object-Name: " + S(step, "name", "Box")
                + "\nRegion: " + S(step, "region", "Here (256, 256)")
                + "\nLocal-Position: " + S(step, "position", "(1, 2, 3)")
                + "\n\n" + body,
            NumLeft = 0,
        };
        if (Local(step).Contains(toId))
        {
            if (!module.Queues.TryGetValue(toId, out List<Mail> list))
                return "nomailbox";
            if (list == null)
                module.Queues[toId] = new List<Mail> { mail };
            else if (list.Count >= module.MaxQueue)
                return "full";
            else
                list.Add(mail);
            module.LastGet[toId] = now + module.Timeout;
            return "queued";
        }
        if (!module.External)
            return "externaloff";
        return "external";
    }

    static string Next(Module module, JsonElement step)
    {
        UUID id = Id(step, "object");
        double now = D(step, "now", 1000);
        Expire(module.Owners, now, ref module.NextOwners);
        ExpireText(module.Prims, now, ref module.NextPrims);
        ExpireText(module.SmtpAddrs, now, ref module.NextSmtp);
        module.LastGet[id] = now + module.Timeout;
        if (module.LastGet.Count > 1 && now > module.NextQueues)
        {
            var stale = new List<UUID>();
            foreach (KeyValuePair<UUID, double> pair in module.LastGet)
            {
                if (pair.Value < now)
                    stale.Add(pair.Key);
            }
            foreach (UUID key in stale)
            {
                module.LastGet.Remove(key);
                module.Queues[key] = null;
            }
            module.NextQueues = now + module.Timeout;
        }
        string sender = S(step, "sender", "");
        string subject = S(step, "subject", "");
        Mail found = null;
        if (module.Queues.TryGetValue(id, out List<Mail> queue) && queue != null && queue.Count > 0)
        {
            bool emptySender = string.IsNullOrEmpty(sender);
            bool emptySubject = string.IsNullOrEmpty(subject);
            for (int i = 0; i < queue.Count; i++)
            {
                Mail mail = queue[i];
                if (emptySender || sender.Equals(mail.Sender, StringComparison.InvariantCultureIgnoreCase)
                    && (emptySubject || subject.Equals(mail.Subject, StringComparison.InvariantCultureIgnoreCase)))
                {
                    found = mail;
                    if (queue.Count == 1)
                    {
                        module.Queues[id] = null;
                        module.LastGet.Remove(id);
                        found.NumLeft = 0;
                    }
                    else
                    {
                        queue.RemoveAt(i);
                        found.NumLeft = queue.Count;
                    }
                    break;
                }
            }
        }
        if (found == null)
        {
            return "next none time=- sender=- subject=- num=- message=- queue="
                + Queue(module, id) + " last=" + Yes(module.LastGet.ContainsKey(id))
                + " smtp=" + Bits(module.SmtpCount);
        }
        return "next mail time=" + Esc(found.Time)
            + " sender=" + Esc(found.Sender)
            + " subject=" + Esc(found.Subject)
            + " num=" + found.NumLeft.ToString(CultureInfo.InvariantCulture)
            + " message=" + Esc(found.Message)
            + " queue=" + Queue(module, id)
            + " last=" + Yes(module.LastGet.ContainsKey(id))
            + " smtp=" + Bits(module.SmtpCount);
    }

    static bool Inter(Module module, string address)
    {
        return address.EndsWith(module.Inter, StringComparison.InvariantCultureIgnoreCase)
            || (module.CheckSpec && address.EndsWith("lsl.secondlife.com", StringComparison.InvariantCultureIgnoreCase));
    }

    static bool Take<T>(Dictionary<T, Bucket> map, T key, double now, double rate, double cap)
    {
        if (map.TryGetValue(key, out Bucket row))
        {
            row.Count += (now - row.Last) * rate;
            row.Last = now;
            if (row.Count > cap)
                row.Count = cap;
            else if (row.Count <= 0)
                return false;
            row.Count -= 1;
            return true;
        }
        if (map.Count >= ThrottleCap)
            return false;
        map[key] = new Bucket { Last = now, Count = cap };
        return true;
    }

    static void Expire<T>(Dictionary<T, Bucket> map, double now, ref double next)
    {
        if (map.Count == 0 || now <= next)
            return;
        double cutoff = now - 3600;
        var stale = new List<T>();
        foreach (KeyValuePair<T, Bucket> pair in map)
        {
            if (pair.Value.Last < cutoff)
                stale.Add(pair.Key);
        }
        foreach (T key in stale)
            map.Remove(key);
        next = now + 3600;
    }

    static void ExpireText(Dictionary<string, Bucket> map, double now, ref double next)
    {
        Expire(map, now, ref next);
    }

    static string DestQueue(Module module, string address)
    {
        int at = address.IndexOf('@');
        if (at < 0 || !UUID.TryParse(address.Substring(0, at), out UUID id))
            return "-";
        return Queue(module, id);
    }

    static string Queue(Module module, UUID id)
    {
        if (!module.Queues.TryGetValue(id, out List<Mail> list))
            return "missing";
        if (list == null)
            return "null";
        return list.Count.ToString(CultureInfo.InvariantCulture);
    }

    static string BucketBits<T>(Dictionary<T, Bucket> map, T key)
    {
        if (!map.TryGetValue(key, out Bucket row))
            return "-";
        return Bits(row.Count);
    }

    static string TextBits(Dictionary<string, Bucket> map, string key)
    {
        if (key.Length == 0 || !map.TryGetValue(key, out Bucket row))
            return "-";
        return Bits(row.Count);
    }

    static string Bits(double value)
    {
        ulong bits = unchecked((ulong)BitConverter.DoubleToInt64Bits(value));
        return bits.ToString("x16");
    }

    static HashSet<UUID> Local(JsonElement step)
    {
        var set = new HashSet<UUID>();
        if (!step.TryGetProperty("local", out JsonElement list) || list.ValueKind != JsonValueKind.Array)
            return set;
        foreach (JsonElement id in list.EnumerateArray())
            set.Add(UUID.Parse(id.GetString()));
        return set;
    }

    static string Esc(string text)
    {
        return text.Replace("\\", "\\\\").Replace("\n", "\\n").Replace("\r", "\\r").Replace("|", "\\|");
    }

    static string Yes(bool value)
    {
        return value ? "yes" : "no";
    }

    static UUID Id(JsonElement item, string name)
    {
        return UUID.Parse(item.GetProperty(name).GetString());
    }

    static string S(JsonElement item, string name, string fallback)
    {
        if (!item.TryGetProperty(name, out JsonElement value) || value.ValueKind == JsonValueKind.Null)
            return fallback;
        return value.GetString();
    }

    static bool B(JsonElement item, string name, bool fallback)
    {
        if (!item.TryGetProperty(name, out JsonElement value))
            return fallback;
        return value.GetBoolean();
    }

    static int I(JsonElement item, string name, int fallback)
    {
        if (!item.TryGetProperty(name, out JsonElement value))
            return fallback;
        return value.GetInt32();
    }

    static long I64(JsonElement item, string name, long fallback)
    {
        if (!item.TryGetProperty(name, out JsonElement value))
            return fallback;
        return value.GetInt64();
    }

    static double D(JsonElement item, string name, double fallback)
    {
        if (!item.TryGetProperty(name, out JsonElement value))
            return fallback;
        return value.GetDouble();
    }
}

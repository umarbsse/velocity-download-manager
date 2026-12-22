using System.Text.RegularExpressions;

namespace Velocity.Core;

/// <summary>
/// Batch downloads: an address with ranges in brackets stands for a series of
/// addresses. <c>[1-20]</c> counts, <c>[001-120]</c> keeps the leading zeros,
/// <c>[a-f]</c> / <c>[A-F]</c> goes through letters, and several ranges
/// combine (<c>/disc[1-2]/track[01-12].mp3</c>). Brackets that are not a
/// range (an IPv6 host such as <c>[::1]</c>) are left alone.
/// </summary>
public static partial class BatchPattern
{
    /// <summary>Most addresses one pattern may produce.</summary>
    public const int MaxAddresses = 10_000;

    [GeneratedRegex(@"\[(?:(?<n1>\d{1,9})-(?<n2>\d{1,9})|(?<c1>[a-z])-(?<c2>[a-z])|(?<c1>[A-Z])-(?<c2>[A-Z]))\]")]
    private static partial Regex Range();

    public static bool HasRange(string text) => Range().IsMatch(text);

    /// <summary>
    /// The addresses <paramref name="pattern"/> stands for, in order; the
    /// pattern itself when it has no range. Throws <see cref="ArgumentException"/>
    /// when it would produce more than <see cref="MaxAddresses"/>.
    /// </summary>
    public static List<string> Expand(string pattern)
    {
        var m = Range().Match(pattern);
        if (!m.Success) return [pattern];
        var values = new List<string>();
        if (m.Groups["n1"].Success)
        {
            string a = m.Groups["n1"].Value, b = m.Groups["n2"].Value;
            long from = long.Parse(a), to = long.Parse(b);
            // Leading zeros (or equal widths with a zero) set the width: [001-120] -> 001…120.
            int width = (a.Length > 1 && a[0] == '0') || (b.Length > 1 && b[0] == '0') ? Math.Max(a.Length, b.Length) : 0;
            long step = from <= to ? 1 : -1;
            if (Math.Abs(to - from) + 1 > MaxAddresses) throw new ArgumentException($"more than {MaxAddresses} addresses");
            for (long i = from; ; i += step)
            {
                values.Add(width > 0 ? i.ToString().PadLeft(width, '0') : i.ToString());
                if (i == to) break;
            }
        }
        else
        {
            char from = m.Groups["c1"].Value[0], to = m.Groups["c2"].Value[0];
            int step = from <= to ? 1 : -1;
            for (char c = from; ; c = (char)(c + step))
            {
                values.Add(c.ToString());
                if (c == to) break;
            }
        }
        string head = pattern[..m.Index], tail = pattern[(m.Index + m.Length)..];
        var rest = Expand(tail);
        if ((long)values.Count * rest.Count > MaxAddresses) throw new ArgumentException($"more than {MaxAddresses} addresses");
        var result = new List<string>(values.Count * rest.Count);
        foreach (var v in values)
            foreach (var r in rest)
                result.Add(head + v + r);
        return result;
    }
}

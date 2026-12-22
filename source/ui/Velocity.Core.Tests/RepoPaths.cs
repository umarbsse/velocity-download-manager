namespace Velocity.Core.Tests;

internal static class RepoPaths
{
    /// <summary>Repository root (the folder containing the Rust workspace Cargo.toml).</summary>
    public static string Root
    {
        get
        {
            var dir = new DirectoryInfo(AppContext.BaseDirectory);
            while (dir is not null && !File.Exists(Path.Combine(dir.FullName, "Cargo.toml")))
                dir = dir.Parent;
            return dir?.FullName ?? throw new InvalidOperationException("repository root not found");
        }
    }

    public static string Fixture(string name) => Path.Combine(Root, "docs", "ipc-fixtures", name + ".json");

    /// <summary>A Rust binary from target/debug (built by `cargo build --workspace`).</summary>
    public static string RustBin(string name)
    {
        var p = Path.Combine(Root, "target", "debug", name + ".exe");
        if (!File.Exists(p))
            throw new InvalidOperationException($"{p} not found; run `cargo build --workspace` first");
        return p;
    }
}

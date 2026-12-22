using Velocity.Core;

namespace Velocity.Core.Tests;

public class BatchPatternTests
{
    [Fact]
    public void NumbersLettersAndPadding()
    {
        Assert.Equal(["https://a.test/f1.jpg", "https://a.test/f2.jpg", "https://a.test/f3.jpg"],
            BatchPattern.Expand("https://a.test/f[1-3].jpg"));
        Assert.Equal(["https://a.test/img008.png", "https://a.test/img009.png", "https://a.test/img010.png", "https://a.test/img011.png"],
            BatchPattern.Expand("https://a.test/img[008-011].png"));
        Assert.Equal(["x/p.c", "x/p.b", "x/p.a"], BatchPattern.Expand("x/p.[c-a]"));
        Assert.Equal(["B", "C"], BatchPattern.Expand("[B-C]"));
    }

    [Fact]
    public void SeveralRangesCombineInOrder() =>
        Assert.Equal(["d1/t01", "d1/t02", "d2/t01", "d2/t02"], BatchPattern.Expand("d[1-2]/t[01-02]"));

    [Fact]
    public void NonRangesAreLeftAlone()
    {
        Assert.False(BatchPattern.HasRange("http://[::1]:8080/file.zip"));
        Assert.Equal(["http://[::1]/a[1-x].zip"], BatchPattern.Expand("http://[::1]/a[1-x].zip"));
        Assert.False(BatchPattern.HasRange("https://a.test/[a-Z]"));
    }

    [Fact]
    public void TooManyIsRefused()
    {
        Assert.Throws<ArgumentException>(() => BatchPattern.Expand("a[1-20000]"));
        Assert.Throws<ArgumentException>(() => BatchPattern.Expand("a[1-200]b[1-200]"));
        Assert.Equal(10_000, BatchPattern.Expand("a[1-100]b[1-100]").Count);
    }
}

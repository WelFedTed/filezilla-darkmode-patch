#Requires -Version 7
<#
.SYNOPSIS
    Draws the patcher's icon and writes patcher/resources/app.ico.

.DESCRIPTION
    An original design (FileZilla's own logo is deliberately not used): an amber
    contrast symbol (a ring, half filled) on a dark tile perforated like a
    postage stamp, the outline of FileZilla's own icon. Every size is rendered directly at that
    size with supersampled anti-aliasing, so the small sizes stay crisp, and the
    PNG and ICO files are written with nothing but .NET's built-in zlib. Output is
    deterministic; the .ico is committed, so this only needs re-running to change
    the design.

.EXAMPLE
    ./scripts/make-icon.ps1
#>
$ErrorActionPreference = 'Stop'
$out = Join-Path (Split-Path $PSScriptRoot -Parent) 'patcher/resources/app.ico'

Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.IO.Compression;

public static class PatcherIcon
{
    // Signed distance (in unit coordinates) to a square centred at (0.5, 0.5)
    // with half-size h; negative inside.
    static double Square(double x, double y, double h)
    {
        return Math.Max(Math.Abs(x - 0.5), Math.Abs(y - 0.5)) - h;
    }

    // Distance to the nearest perforation edge (negative inside a hole): ten
    // round bites centred on each edge of the square, corners included, as on
    // a postage stamp (the shape of FileZilla's own icon).
    static double Perforations(double x, double y, double h)
    {
        const int Steps = 9;
        double r = 0.0332 * 2 * h, lo = 0.5 - h, best = double.MaxValue;
        for (int k = 0; k <= Steps; k++)
        {
            double t = lo + k * 2 * h / Steps;
            foreach (var (cx, cy) in new[] { (t, lo), (t, 1 - lo), (lo, t), (1 - lo, t) })
                best = Math.Min(best, Math.Sqrt((x - cx) * (x - cx) + (y - cy) * (y - cy)) - r);
        }
        return best;
    }

    static bool InCircle(double x, double y, double cx, double cy, double r)
    {
        return (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r;
    }

    // Colour (straight RGB) and alpha of the design at one point.
    static void Sample(double x, double y, out double R, out double G, out double B, out double A)
    {
        R = G = B = A = 0;
        // Contrast symbol: an amber ring, its left half filled amber and its
        // right half dark: light and dark side by side.
        if (InCircle(x, y, 0.5, 0.5, 0.305))
        {
            bool amber = x <= 0.5 || !InCircle(x, y, 0.5, 0.5, 0.255);
            if (amber) { R = 0xf5; G = 0xc5; B = 0x42; }
            else { R = G = B = 0x1f; }
            A = 1;
            return;
        }

        const double H = 0.48;
        double d = Square(x, y, H), p = Perforations(x, y, H);
        if (d > 0 || p < 0) return;
        // Tile: vertical gradient, with a slightly lighter rim (following the
        // perforations) so it reads on dark taskbars.
        double t = Math.Clamp((y - 0.02) / 0.96, 0, 1);
        double c = 0x3c + (0x1a - 0x3c) * t;
        if (d > -0.03 || p < 0.03) c = Math.Max(c, 0x50);
        R = G = B = c; A = 1;
    }

    public static byte[] Png(int size)
    {
        int ss = size <= 32 ? 8 : 4; // samples per axis
        var rgba = new byte[size * size * 4];
        for (int py = 0; py < size; py++)
        for (int px = 0; px < size; px++)
        {
            double r = 0, g = 0, b = 0, a = 0;
            for (int sy = 0; sy < ss; sy++)
            for (int sx = 0; sx < ss; sx++)
            {
                Sample((px + (sx + 0.5) / ss) / size, (py + (sy + 0.5) / ss) / size,
                       out double R, out double G, out double B, out double A);
                r += R * A; g += G * A; b += B * A; a += A;
            }
            int i = (py * size + px) * 4;
            if (a > 0)
            {
                rgba[i] = (byte)Math.Round(r / a);
                rgba[i + 1] = (byte)Math.Round(g / a);
                rgba[i + 2] = (byte)Math.Round(b / a);
            }
            rgba[i + 3] = (byte)Math.Round(255 * a / (ss * ss));
        }
        return EncodePng(size, rgba);
    }

    static byte[] EncodePng(int size, byte[] rgba)
    {
        var raw = new MemoryStream();
        for (int y = 0; y < size; y++)
        {
            raw.WriteByte(0); // filter: none
            raw.Write(rgba, y * size * 4, size * 4);
        }
        var idat = new MemoryStream();
        using (var z = new ZLibStream(idat, CompressionLevel.SmallestSize, true))
            raw.WriteTo(z);

        var png = new MemoryStream();
        png.Write(new byte[] { 0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A });
        var ihdr = new byte[13];
        WriteBE(ihdr, 0, (uint)size);
        WriteBE(ihdr, 4, (uint)size);
        ihdr[8] = 8; // bit depth
        ihdr[9] = 6; // RGBA
        Chunk(png, "IHDR", ihdr);
        Chunk(png, "IDAT", idat.ToArray());
        Chunk(png, "IEND", new byte[0]);
        return png.ToArray();
    }

    static void Chunk(Stream s, string type, byte[] data)
    {
        var len = new byte[4];
        WriteBE(len, 0, (uint)data.Length);
        s.Write(len);
        var body = new byte[4 + data.Length];
        for (int i = 0; i < 4; i++) body[i] = (byte)type[i];
        Buffer.BlockCopy(data, 0, body, 4, data.Length);
        s.Write(body);
        var crc = new byte[4];
        WriteBE(crc, 0, Crc32(body));
        s.Write(crc);
    }

    static uint Crc32(byte[] data)
    {
        uint c = 0xFFFFFFFF;
        foreach (byte b in data)
        {
            c ^= b;
            for (int k = 0; k < 8; k++) c = (c & 1) != 0 ? 0xEDB88320 ^ (c >> 1) : c >> 1;
        }
        return c ^ 0xFFFFFFFF;
    }

    static void WriteBE(byte[] buf, int at, uint v)
    {
        buf[at] = (byte)(v >> 24); buf[at + 1] = (byte)(v >> 16);
        buf[at + 2] = (byte)(v >> 8); buf[at + 3] = (byte)v;
    }

    // An .ico holding one PNG image per size (supported since Windows Vista).
    public static void WriteIco(string path, int[] sizes)
    {
        var images = new byte[sizes.Length][];
        for (int i = 0; i < sizes.Length; i++) images[i] = Png(sizes[i]);
        using var f = new BinaryWriter(File.Create(path));
        f.Write((ushort)0); f.Write((ushort)1); f.Write((ushort)sizes.Length);
        int offset = 6 + 16 * sizes.Length;
        for (int i = 0; i < sizes.Length; i++)
        {
            byte dim = (byte)(sizes[i] >= 256 ? 0 : sizes[i]);
            f.Write(dim); f.Write(dim); f.Write((byte)0); f.Write((byte)0);
            f.Write((ushort)1); f.Write((ushort)32);
            f.Write((uint)images[i].Length); f.Write((uint)offset);
            offset += images[i].Length;
        }
        foreach (var img in images) f.Write(img);
    }
}
'@

[PatcherIcon]::WriteIco($out, [int[]](16, 20, 24, 32, 40, 48, 64, 256))
$size = (Get-Item $out).Length
Write-Host "==> Wrote $out ($size bytes)" -ForegroundColor Green

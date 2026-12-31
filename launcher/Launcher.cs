// Visix launcher: one window that picks the game folder, fetches NVIDIA's own
// files from NVIDIA's own releases, and starts the layer (bin\larp.exe).
// Built with the .NET Framework compiler that ships with Windows (C# 5).
// SPDX-License-Identifier: GPL-3.0-or-later
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.IO.Compression;
using System.Net;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyTitle("Visix")]
[assembly: AssemblyProduct("Visix")]
[assembly: AssemblyDescription("Visix launcher")]
[assembly: AssemblyCompany("Visix (GPL-3.0-or-later)")]
[assembly: AssemblyVersion("1.0.8.0")]
[assembly: AssemblyFileVersion("1.0.8.0")]

namespace Visix
{
    static class Paths
    {
        public const string GameExe = "game_scarlett_master.exe";
        public const string TitleId = "7952987A";
        public static string Root = AppDomain.CurrentDomain.BaseDirectory.TrimEnd('\\');
        public static string Bin { get { return Path.Combine(Root, "bin"); } }
        public static string Engine { get { return Path.Combine(Bin, "larp.exe"); } }
        public static string DefaultCache { get { return Path.Combine(Root, "cache"); } }
        /// Where the player put it (CacheFolder), else beside this program.
        public static string Cache
        {
            get
            {
                string own = File.Exists(CacheDirFile) ? File.ReadAllText(CacheDirFile).Trim() : "";
                return own == "" ? DefaultCache : own;
            }
        }
        public static string CacheDirFile { get { return Path.Combine(Root, "cache-dir.txt"); } }
        public static string Data { get { return Path.Combine(Root, "data"); } }
        /// The pictures of the game's photo studio.
        public static string Shots { get { return Path.Combine(Root, "screenshots"); } }
        public static string Logs { get { return Path.Combine(Root, "logs"); } }
        public static string GameDirFile { get { return Path.Combine(Root, "game-dir.txt"); } }
        public static string LauncherIni { get { return Path.Combine(Root, "launcher.ini"); } }
        public static string EnvFile { get { return Path.Combine(Bin, "visix.env"); } }
        /// The game menu's own file, beside the settings.
        public static string MenuIni { get { return Path.Combine(Data, TitleId, "menu_style.ini"); } }
        /// The first that is there of the places the layer looks in, else the one it is told of.
        public static string ControlsIni
        {
            get
            {
                string first = Path.Combine(Root, "controls.ini");
                foreach (string p in new[] { first, Path.Combine(Data, TitleId, "controls.ini"), Path.Combine(Bin, "controls.ini") })
                    if (File.Exists(p)) return p;
                return first;
            }
        }
        public static string SettingsIni { get { return Path.Combine(Data, TitleId, "settings.ini"); } }
        /// The folder of a copy of the source this one is in, where the program refuses to keep what it makes; else null.
        public static string Source
        {
            get
            {
                for (string d = Root; !string.IsNullOrEmpty(d); d = Path.GetDirectoryName(d))
                    if (File.Exists(Path.Combine(d, ".larp-root"))) return d;
                return null;
            }
        }
    }

    /// The graphics card and memory of this computer.
    class Machine
    {
        public string Gpu = "";
        public long VramMb;
        public long RamMb;
        public bool Avx2;
        public int WindowsBuild;
        /// NVIDIA's driver as 62147 for 621.47; 0 if not known.
        public int Driver;

        [StructLayout(LayoutKind.Sequential)]
        class MemoryStatus
        {
            public uint Length = 64, Load;
            public ulong Total, Avail, PageTotal, PageAvail, VirtualTotal, VirtualAvail, Extended;
        }
        [DllImport("kernel32.dll")] static extern bool GlobalMemoryStatusEx([In, Out] MemoryStatus m);
        [DllImport("kernel32.dll")] static extern bool IsProcessorFeaturePresent(uint feature);

        /// Memory free now, in MB; -1 if not known.
        public static long FreeRamMb()
        {
            try { var m = new MemoryStatus(); if (GlobalMemoryStatusEx(m)) return (long)(m.Avail >> 20); }
            catch (Exception) { }
            return -1;
        }

        /// The game holds some 5.6 GB at its menu, and its preparation goes down to two workers with less
        /// than 2 GB left (larp-gpu, pipeline/make.rs): below both together it takes very long.
        public static bool LowRam(long freeMb) { return freeMb >= 0 && freeMb < 7700; }

        public bool Nvidia { get { return Gpu.IndexOf("NVIDIA", StringComparison.OrdinalIgnoreCase) >= 0; } }
        /// 20, 30, 40, 50 for a GeForce RTX card, else 0.
        public int RtxSeries { get { return Series(Gpu); } }

        public static int Series(string gpu)
        {
            Match m = Regex.Match(gpu, @"GeForce RTX (\d{2})\d{2}\b", RegexOptions.IgnoreCase);
            return m.Success ? int.Parse(m.Groups[1].Value) : 0;
        }

        /// "32.0.16.2147" is NVIDIA's 621.47: the last five digits.
        public static int DriverOf(string version)
        {
            string d = Regex.Replace(version ?? "", @"\D", "");
            return d.Length < 5 ? 0 : int.Parse(d.Substring(d.Length - 5));
        }

        /// The streamed-memory budget in MB (as in the build this came from).
        public static int StreamBudget(long vramMb)
        {
            if (vramMb <= 0) return 4500;
            if (vramMb < 5000) return 3000;
            if (vramMb < 7000) return 4000;
            if (vramMb < 11000) return 4500;
            return 7000;
        }

        /// Whether Microsoft's Visual C++ runtime, which larp.exe is linked to, is installed.
        public static bool VcRuntime()
        {
            foreach (string n in new[] { "vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll" })
                if (!File.Exists(Path.Combine(Environment.SystemDirectory, n))) return false;
            return true;
        }
        public const string VcUrl = "https://aka.ms/vs/17/release/vc_redist.x64.exe";

        /// A computer to show in place of this one (the tests').
        public static Machine Pretend = null;

        public static Machine Read()
        {
            if (Pretend != null) return Pretend;
            var r = new Machine();
            try
            {
                using (RegistryKey c = Registry.LocalMachine.OpenSubKey(
                    @"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}"))
                    foreach (string n in c.GetSubKeyNames())
                    {
                        if (!Regex.IsMatch(n, @"^\d{4}$")) continue;
                        using (RegistryKey k = c.OpenSubKey(n))
                        {
                            if (k == null) continue;
                            string name = k.GetValue("DriverDesc") as string;
                            object size = k.GetValue("HardwareInformation.qwMemorySize");
                            if (name == null || !(size is long)) continue;
                            long mb = (long)size >> 20;
                            if (mb > r.VramMb) { r.VramMb = mb; r.Gpu = name; r.Driver = DriverOf(k.GetValue("DriverVersion") as string); }
                        }
                    }
            }
            catch (Exception) { }
            try
            {
                var m = new MemoryStatus();
                if (GlobalMemoryStatusEx(m)) r.RamMb = (long)(m.Total >> 20);
            }
            catch (Exception) { }
            r.Avx2 = IsProcessorFeaturePresent(40);
            try
            {
                using (RegistryKey k = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Microsoft\Windows NT\CurrentVersion"))
                    int.TryParse(k.GetValue("CurrentBuildNumber") as string, out r.WindowsBuild);
            }
            catch (Exception) { }
            return r;
        }
    }

    /// `key = value` files: the game's settings.ini (its comments and order are
    /// kept) and the launcher's own.
    static class Ini
    {
        static bool Entry(string line, out string key, out string value)
        {
            key = value = null;
            string t = line.Trim();
            if (t.Length == 0 || t[0] == ';' || t[0] == '#' || t[0] == '[') return false;
            int at = t.IndexOf('=');
            if (at < 0) return false;
            key = t.Substring(0, at).Trim();
            value = t.Substring(at + 1).Split(';', '#')[0].Trim();
            return true;
        }

        public static string Get(string path, string key)
        {
            string found;
            Dictionary<string, string> all = All(path);
            return all != null && all.TryGetValue(key, out found) ? found : null;
        }

        class Read { public DateTime Time; public long Size; public Dictionary<string, string> Lines; }
        static readonly Dictionary<string, Read> known = new Dictionary<string, Read>(StringComparer.OrdinalIgnoreCase);

        /// Every key of the file, read again once the file has changed.
        static Dictionary<string, string> All(string path)
        {
            var now = new FileInfo(path);
            if (!now.Exists) return null;
            Read r;
            if (known.TryGetValue(path, out r) && r.Time == now.LastWriteTimeUtc && r.Size == now.Length) return r.Lines;
            r = new Read { Time = now.LastWriteTimeUtc, Size = now.Length, Lines = new Dictionary<string, string>() };
            string k, v;
            foreach (string line in File.ReadAllLines(path, Encoding.UTF8)) if (Entry(line, out k, out v)) r.Lines[k] = v;
            known[path] = r;
            return r.Lines;
        }

        public static void Set(string path, string section, string key, string value)
        {
            var lines = new List<string>();
            if (File.Exists(path)) lines.AddRange(File.ReadAllLines(path, Encoding.UTF8));
            string text = key + " = " + value, k, v;
            int at = lines.FindLastIndex(delegate(string l) { return Entry(l, out k, out v) && k == key; });
            if (at >= 0) lines[at] = text;
            else if (section == null) lines.Add(text);
            else
            {
                string header = "[" + section + "]";
                int s = lines.FindIndex(delegate(string l) { return l.Trim() == header; });
                if (s < 0) { lines.Add(header); s = lines.Count - 1; }
                lines.Insert(s + 1, text);
            }
            Write(path, lines);
        }

        public static void Remove(string path, string key)
        {
            if (Get(path, key) == null) return;
            var lines = new List<string>(File.ReadAllLines(path, Encoding.UTF8));
            string k, v;
            lines.RemoveAll(delegate(string l) { return Entry(l, out k, out v) && k == key; });
            Write(path, lines);
        }

        static void Write(string path, List<string> lines)
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path));
            string temp = path + ".yeni";
            known.Remove(path);
            File.WriteAllLines(temp, lines.ToArray(), new UTF8Encoding(false));
            if (File.Exists(path)) File.Replace(temp, path, null);
            else File.Move(temp, path);
        }
    }

    /// The launcher's texts: lang\<code>.txt, built into the exe. The codes are the layer's.
    static class Say
    {
        public static readonly string[] Codes = { "en", "tr", "de", "es", "fr", "pl", "pt-BR", "ru", "zh-CN", "zh-TW" };
        static readonly Dictionary<string, Dictionary<string, string>> read = new Dictionary<string, Dictionary<string, string>>();
        public static string Code = "en";

        public static Dictionary<string, string> Texts(string code)
        {
            Dictionary<string, string> d;
            if (read.TryGetValue(code, out d)) return d;
            d = new Dictionary<string, string>();
            using (var r = new StreamReader(Assembly.GetExecutingAssembly().GetManifestResourceStream(code + ".txt"), Encoding.UTF8))
                for (string l; (l = r.ReadLine()) != null; )
                {
                    int at = l.IndexOf(" = ", StringComparison.Ordinal);
                    if (at > 0) d.Add(l.Substring(0, at), l.Substring(at + 3).Replace(@"\\", "\0").Replace(@"\n", "\n").Replace('\0', '\\'));
                }
            return read[code] = d;
        }

        public static string S(string key, params object[] with)
        {
            string t;
            if (!Texts(Code).TryGetValue(key, out t) && !Texts("en").TryGetValue(key, out t)) return key;
            return with.Length == 0 ? t : string.Format(t, with);
        }

        static readonly Dictionary<string, Dictionary<string, object>> engine = new Dictionary<string, Dictionary<string, object>>();

        /// A text of the layer's own menu (locales\<code>.json), so that both menus say the same.
        public static string Menu(string key) { return Menu(key, false); }

        /// The same of Visix Hustler's menu (hustler\locales); what that has not is taken from the layer's.
        public static string Menu(string key, bool hustler)
        {
            foreach (string code in new[] { Code, "en" })
            {
                Dictionary<string, object> d;
                string file = (hustler ? "hustler." : "menu.") + code + ".json";
                if (!engine.TryGetValue(file, out d))
                    using (var r = new StreamReader(Assembly.GetExecutingAssembly().GetManifestResourceStream(file), Encoding.UTF8))
                    {
                        // (Its texts are longer than the reader's usual limit together.)
                        var json = new System.Web.Script.Serialization.JavaScriptSerializer { MaxJsonLength = int.MaxValue };
                        var all = (Dictionary<string, object>)json.DeserializeObject(r.ReadToEnd());
                        engine[file] = d = (Dictionary<string, object>)all["messages"];
                    }
                object t;
                string own;
                if (d.TryGetValue(key, out t)) return (string)t;
                // A few the layer has in English only.
                if (Texts(code).TryGetValue(key, out own)) return own;
            }
            return hustler ? Menu(key, false) : null;
        }

        /// The language of Windows, or English.
        public static string Match(string culture)
        {
            string c = culture.ToLowerInvariant();
            if (c.StartsWith("zh")) return Regex.IsMatch(c, "hant|tw|hk|mo") ? "zh-TW" : "zh-CN";
            foreach (string code in Codes) if (c.Split('-')[0] == code.Split('-')[0]) return code;
            return "en";
        }

        public static void Choose()
        {
            string saved = Ini.Get(Paths.LauncherIni, "language");
            Code = Array.IndexOf(Codes, saved) >= 0 ? saved : Match(System.Globalization.CultureInfo.CurrentUICulture.Name);
        }
    }

    /// A file on a web server read as a seekable stream, in blocks: a few small
    /// files of a large zip are taken without the rest of it.
    class WebFile : Stream
    {
        const int Block = 1 << 20;
        readonly string url;
        readonly long length;
        long position;
        readonly Dictionary<long, byte[]> blocks = new Dictionary<long, byte[]>();
        public long Received;

        public WebFile(string url)
        {
            this.url = url;
            using (HttpWebResponse r = Ask(0, 0))
            {
                string range = r.Headers["Content-Range"];
                if (r.StatusCode != HttpStatusCode.PartialContent || range == null)
                    throw new IOException(Say.S("web.range"));
                length = long.Parse(range.Substring(range.IndexOf('/') + 1));
            }
        }

        HttpWebResponse Ask(long from, long to)
        {
            var q = (HttpWebRequest)WebRequest.Create(url);
            q.UserAgent = "Visix";
            q.Timeout = 30000;
            q.ReadWriteTimeout = 30000;
            q.AddRange(from, to);
            return (HttpWebResponse)q.GetResponse();
        }

        byte[] Get(long index)
        {
            byte[] b;
            if (blocks.TryGetValue(index, out b)) return b;
            long from = index * Block, to = Math.Min(length, from + Block) - 1;
            b = new byte[to - from + 1];
            using (HttpWebResponse r = Ask(from, to))
            using (Stream s = r.GetResponseStream())
            {
                if (r.StatusCode != HttpStatusCode.PartialContent) throw new IOException(Say.S("web.range"));
                int at = 0;
                while (at < b.Length)
                {
                    int n = s.Read(b, at, b.Length - at);
                    if (n <= 0) throw new IOException(Say.S("web.cut"));
                    at += n;
                }
            }
            Received += b.Length;
            blocks[index] = b;
            return b;
        }

        public override int Read(byte[] buffer, int offset, int count)
        {
            if (position >= length || count <= 0) return 0;
            byte[] b = Get(position / Block);
            int at = (int)(position % Block);
            int n = Math.Min(count, b.Length - at);
            Buffer.BlockCopy(b, at, buffer, offset, n);
            position += n;
            return n;
        }
        public override long Seek(long offset, SeekOrigin origin)
        {
            position = origin == SeekOrigin.Begin ? offset : origin == SeekOrigin.Current ? position + offset : length + offset;
            return position;
        }
        public override bool CanRead { get { return true; } }
        public override bool CanSeek { get { return true; } }
        public override bool CanWrite { get { return false; } }
        public override long Length { get { return length; } }
        public override long Position { get { return position; } set { position = value; } }
        public override void Flush() { }
        public override void SetLength(long value) { throw new NotSupportedException(); }
        public override void Write(byte[] b, int o, int c) { throw new NotSupportedException(); }
    }

    class NvFile
    {
        public string Name, Folder, Sha256;
        public long Size;
        public bool Zipped;
        public NvFile(string folder, string name, long size, string sha, bool zipped)
        { Folder = folder; Name = name; Size = size; Sha256 = sha; Zipped = zipped; }
        public string Target { get { return Path.Combine(Paths.Bin, Folder, Name); } }
    }

    /// NVIDIA's files. Their licence keeps them out of a GPL package, so each
    /// computer takes them from NVIDIA's releases; every one is checked
    /// against the digest of the file this build was played with.
    static class Nvidia
    {
        public static string DlssBase = "https://raw.githubusercontent.com/NVIDIA/DLSS/v310.9.16/lib/Windows_x86_64/rel/";
        public static string StreamlineZip = "https://github.com/NVIDIAGameWorks/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip";
        public const string LicenceUrl = "https://github.com/NVIDIA/DLSS/blob/v310.9.16/LICENSE.txt";

        public static NvFile[] All = {
            new NvFile("dlss", "nvngx_dlss.dll", 58956912, "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e", false),
            new NvFile("dlss", "nvngx_dlssd.dll", 48343664, "b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee", false),
            new NvFile("dlss", "nvngx_dlssg.dll", 7506544, "8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7", false),
            new NvFile("streamline", "nvngx_dlssg.dll", 7506544, "8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7", false),
            new NvFile("streamline", "sl.common.dll", 843904, "38eea3b4209afc455636ea372b5933d65fcc13becec6c84d101dcfc4d8648f75", true),
            new NvFile("streamline", "sl.dlss_g.dll", 637056, "3ed9538df724993bea8a050195a6a78b9c8c8a566d5b05ade477aab3c390e90f", true),
            new NvFile("streamline", "sl.interposer.dll", 652928, "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf", true),
            new NvFile("streamline", "sl.pcl.dll", 360064, "5698c38e722318681f215c9fe68e45b9bedd51378acc699d8eee26e961e57770", true),
            new NvFile("streamline", "sl.reflex.dll", 388736, "443577e869352436ff7ec8f4d9c90418d3e95368436ce219261e0f4f07a38122", true),
        };

        public static List<NvFile> Missing()
        {
            var r = new List<NvFile>();
            foreach (NvFile f in All)
            {
                var i = new FileInfo(f.Target);
                if (!i.Exists || i.Length != f.Size) r.Add(f);
            }
            return r;
        }

        public static string Digest(string path)
        {
            using (SHA256 h = SHA256.Create())
            using (FileStream s = File.OpenRead(path))
                return BitConverter.ToString(h.ComputeHash(s)).Replace("-", "").ToLowerInvariant();
        }

        static void Place(NvFile f, string temp)
        {
            if (Digest(temp) != f.Sha256)
            {
                File.Delete(temp);
                throw new InvalidDataException(Say.S("web.wrong", f.Name));
            }
            if (File.Exists(f.Target)) File.Delete(f.Target);
            File.Move(temp, f.Target);
        }

        /// Takes every missing file. `progress` gets a text and 0 to 100.
        public static void Fetch(Action<string, int> progress)
        {
            ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12;
            List<NvFile> missing = Missing();
            long total = 0, done = 0;
            foreach (NvFile f in missing) total += f.Size;
            ZipArchive zip = null;
            try
            {
                foreach (NvFile f in missing)
                {
                    Directory.CreateDirectory(Path.GetDirectoryName(f.Target));
                    string temp = f.Target + ".indiriliyor";
                    progress(f.Name, (int)(done * 100 / total));
                    NvFile same = Array.Find(All, delegate(NvFile o) {
                        return o != f && o.Sha256 == f.Sha256 && File.Exists(o.Target); });
                    if (same != null) File.Copy(same.Target, temp, true);
                    else if (f.Zipped)
                    {
                        if (zip == null) zip = new ZipArchive(new WebFile(StreamlineZip), ZipArchiveMode.Read);
                        ZipArchiveEntry e = zip.GetEntry("bin/x64/" + f.Name);
                        if (e == null) throw new InvalidDataException(Say.S("web.none", f.Name));
                        using (Stream s = e.Open()) Save(s, temp, f, done, total, progress);
                    }
                    else
                    {
                        var q = (HttpWebRequest)WebRequest.Create(DlssBase + f.Name);
                        q.UserAgent = "Visix";
                        q.Timeout = 30000;
                        q.ReadWriteTimeout = 30000;
                        using (WebResponse r = q.GetResponse())
                        using (Stream s = r.GetResponseStream()) Save(s, temp, f, done, total, progress);
                    }
                    Place(f, temp);
                    done += f.Size;
                }
                progress("NVIDIA", 100);
            }
            finally { if (zip != null) zip.Dispose(); }
        }

        public static void Save(Stream from, string path, NvFile f, long done, long total, Action<string, int> progress)
        {
            var b = new byte[1 << 16];
            long got = 0;
            int last = -1;
            using (FileStream to = File.Create(path))
                while (true)
                {
                    int n = from.Read(b, 0, b.Length);
                    if (n <= 0) break;
                    got += n;
                    if (got > f.Size) throw new InvalidDataException(Say.S("web.big", f.Name));
                    to.Write(b, 0, n);
                    int pct = (int)((done + got) * 100 / total);
                    if (pct != last) { last = pct; progress(f.Name, pct); }
                }
        }
    }

    /// Whether a newer Visix is out: asked of its releases page once, when the launcher opens. It only says so;
    /// nothing is downloaded, and nothing but the request itself goes out. `updates = off` in launcher.ini ends it.
    static class Updates
    {
        public const string Page = "https://github.com/six6336/Visix/releases/latest";
        public static string Url = "https://api.github.com/repos/six6336/Visix/releases/latest";
        /// The newer version found, else null.
        public static string Newer;
        static bool asked;

        public static bool First()
        {
            bool first = !asked && Ini.Get(Paths.LauncherIni, "updates") != "off";
            asked = true;
            return first;
        }

        /// No connection, or an answer that is not understood: no news.
        public static void Look()
        {
            try
            {
                ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12;
                WebRequest q = WebRequest.Create(Url);
                q.Timeout = 10000;
                var h = q as HttpWebRequest;
                if (h != null) { h.UserAgent = "Visix"; h.ReadWriteTimeout = 10000; }
                using (WebResponse r = q.GetResponse())
                using (var s = new StreamReader(r.GetResponseStream(), Encoding.UTF8))
                    Newer = Read(s.ReadToEnd(), Assembly.GetExecutingAssembly().GetName().Version);
            }
            catch (Exception) { }
        }

        /// The version the page's answer names, if it is above `own`.
        public static string Read(string answer, Version own)
        {
            Match m = Regex.Match(answer, "\"tag_name\"\\s*:\\s*\"v?(\\d{1,5}\\.\\d{1,5}\\.\\d{1,5})\"");
            return m.Success && new Version(m.Groups[1].Value) > new Version(own.Major, own.Minor, own.Build) ? m.Groups[1].Value : null;
        }

        /// The window about it comes once for each version; the button stays.
        public static bool Told
        {
            get { return Ini.Get(Paths.LauncherIni, "update_told") == Newer; }
            set { if (value) Ini.Set(Paths.LauncherIni, "visix", "update_told", Newer); }
        }
    }

    /// MFG Unlocker by dashdogy, for 3x and 4x on RTX 20 and 30. Not in the package;
    /// taken from its author's release when the player asks, and only that release.
    static class MfgUnlocker
    {
        public const string Page = "https://github.com/dashdogy/MFG-Unlocker";
        public static string Url = Page + "/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip";
        public static long Size = 5365303;
        public static string Sha256 = "004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222";
        public const string Dll = "MFGUnlocker.dll";
        const long MostDll = 64L << 20;

        public static void Fetch(Action<string, int> progress)
        {
            ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12;
            var q = (HttpWebRequest)WebRequest.Create(Url);
            q.UserAgent = "Visix"; q.Timeout = 30000; q.ReadWriteTimeout = 30000;
            var zip = new MemoryStream();
            using (WebResponse r = q.GetResponse())
            using (Stream s = r.GetResponseStream())
            {
                var b = new byte[1 << 16];
                int n, last = -1;
                while ((n = s.Read(b, 0, b.Length)) > 0)
                {
                    zip.Write(b, 0, n);
                    if (zip.Length > Size) break;
                    int pct = (int)(zip.Length * 100 / Size);
                    if (pct != last) { last = pct; progress(Dll, pct); }
                }
            }
            zip.Position = 0;
            string got;
            using (SHA256 h = SHA256.Create()) got = BitConverter.ToString(h.ComputeHash(zip)).Replace("-", "").ToLowerInvariant();
            if (zip.Length != Size || got != Sha256)
                throw new InvalidDataException(Say.S("mfg.wrong"));
            zip.Position = 0;
            using (var a = new ZipArchive(zip, ZipArchiveMode.Read))
            {
                ZipArchiveEntry e = a.GetEntry(Dll);
                if (e == null || e.Length > MostDll) throw new InvalidDataException(Say.S("web.none", Dll));
                Directory.CreateDirectory(Engine.MfgFolder);
                string target = Path.Combine(Engine.MfgFolder, Dll), temp = target + ".indiriliyor";
                using (Stream s = e.Open())
                using (FileStream to = File.Create(temp)) s.CopyTo(to);
                if (File.Exists(target)) File.Delete(target);
                File.Move(temp, target);
            }
        }

        /// Whether the player put its DLL in bin\mfg. It is not in the package: it cannot be
        /// built from its published source, and it carries program data under Intel's terms.
        public static bool Installed
        {
            get { return File.Exists(Path.Combine(Engine.MfgFolder, Dll)) || File.Exists(Path.Combine(Engine.MfgFolder, "winmm.dll")); }
        }

        public static void Remove()
        {
            foreach (string n in new[] { Dll, "winmm.dll" })
            {
                string f = Path.Combine(Engine.MfgFolder, n);
                if (File.Exists(f)) File.Delete(f);
            }
        }
    }

    /// Intel XeSS frame generation (the layer's own, LARP_XESS_FG): any card, 2x off Intel's. Intel's two
    /// files are not in the package; they are taken from Intel's repository when the player asks and go into
    /// bin\xess, where the layer looks first. XeMFG's are the same two beside larp.exe, and stay its own.
    static class Xess
    {
        public const string Page = "https://github.com/intel/xess";
        /// In the frames list of the main window; settings.ini has "off" with it.
        public const string Value = "xess";

        static List<NvFile> All()
        {
            var r = new List<NvFile>();
            foreach (NvFile f in Xemfg.All) if (f.Folder == "") r.Add(new NvFile("xess", f.Name, f.Size, f.Sha256, false));
            return r;
        }

        /// Both are there; another version of the player's own is as good.
        public static bool Installed { get { return All().TrueForAll(delegate(NvFile f) { return File.Exists(f.Target); }); } }

        public static bool Chosen
        {
            get { return Ini.Get(Paths.LauncherIni, "xess_fg") == "on" && Installed; }
            set { if (value || Ini.Get(Paths.LauncherIni, "xess_fg") != null) Ini.Set(Paths.LauncherIni, "visix", "xess_fg", value ? "on" : "off"); }
        }

        /// The same file where XeMFG or the player's OptiScaler has it, or null.
        static string Near(NvFile f)
        {
            foreach (string p in new[] { Path.Combine(Paths.Bin, f.Name), Path.Combine(Paths.Bin, "OptiScaler", f.Name) }) if (Xemfg.Right(p, f)) return p;
            return null;
        }

        public static long DownloadMb()
        {
            long n = 0;
            foreach (NvFile f in All()) if (!File.Exists(f.Target) && Near(f) == null) n += f.Size;
            return (n + 999999) / 1000000;
        }

        public static void Fetch(Action<string, int> progress)
        {
            ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12;
            long total = 0, done = 0;
            foreach (NvFile f in All()) total += f.Size;
            foreach (NvFile f in All())
            {
                progress(f.Name, (int)(done * 100 / total));
                if (!File.Exists(f.Target))
                {
                    Directory.CreateDirectory(Path.GetDirectoryName(f.Target));
                    string temp = f.Target + ".indiriliyor", near = Near(f);
                    try
                    {
                        if (near != null) File.Copy(near, temp, true);
                        else
                        {
                            WebRequest q = WebRequest.Create(Xemfg.IntelBase + f.Name);
                            q.Timeout = 30000;
                            var h = q as HttpWebRequest;
                            if (h != null) { h.UserAgent = "Visix"; h.ReadWriteTimeout = 30000; }
                            using (WebResponse r = q.GetResponse())
                            using (Stream s = r.GetResponseStream()) Nvidia.Save(s, temp, f, done, total, progress);
                        }
                        if (!Xemfg.Right(temp, f)) throw new InvalidDataException(Say.S("web.wrong", f.Name));
                        File.Move(temp, f.Target);
                    }
                    finally { if (File.Exists(temp)) File.Delete(temp); }
                }
                done += f.Size;
            }
            progress("XeSS", 100);
        }
    }

    /// XeMFG: Intel's frame generation model shown by NVIDIA's DLSS-G, up to 6x, by MFG Unlock
    /// (mavismmg, MIT). Offered on every card. Not in the package; its author's release and
    /// Intel's own files are taken when the player asks, and only the versions below. The layer
    /// loads the DLL (LARP_MFG_UNLOCKER_DLL); it looks for Intel's two and its settings beside larp.exe.
    static class Xemfg
    {
        public const string Page = "https://github.com/mavismmg/MFGAdaUnlock-RenoDx";
        public static string DllBase = Page + "/releases/download/2.0.0/";
        public static string IntelBase = "https://raw.githubusercontent.com/intel/xess/de0fb9c1c510661c571164e1418ceca8101dab69/bin/";
        const string Aside = ".yedek-xemfg";

        /// The DLL last: with it in place the whole is.
        public static NvFile[] All = {
            new NvFile("", "libxess_fg.dll", 22957432, "ec5e0c65e075570c6ede72618bb666d0be0c2e10b2ea9762c0fe8cb8e375ab27", false),
            new NvFile("", "libxell.dll", 415368, "d2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7", false),
            new NvFile("mfg", "mfgunlock-standalone.dll", 21847040, "42d65586c2b17073faf8ce52219182e456dfe41b9442ce3d13ff0808db3e6d78", false),
        };

        static NvFile Main { get { return All[All.Length - 1]; } }
        public static string Dll { get { return Main.Target; } }
        /// The names this launcher put beside larp.exe: only those are taken away again.
        static string Placed { get { return Path.Combine(Engine.MfgFolder, "xemfg.txt"); } }
        static string HustlerPlaced { get { return Path.Combine(Engine.MfgFolder, "xemfg-hustler.txt"); } }
        public static string Settings { get { return Path.Combine(Paths.Bin, "MFGAdaUnlock.ini"); } }
        public static string CoreSettings { get { return Path.Combine(Paths.Bin, "MFGUnlock-Core.ini"); } }

        public static bool Installed
        {
            get { var i = new FileInfo(Dll); return i.Exists && i.Length == Main.Size; }
        }

        /// What to say of it after an install: ready only with the NVIDIA files it works through.
        public static string Said() { return !Installed ? "mfg.gone" : Nvidia.Missing().Count > 0 ? "xe.nvidia" : "xe.ready"; }

        public static bool Right(string path, NvFile f)
        {
            var i = new FileInfo(path);
            return i.Exists && i.Length == f.Size && Nvidia.Digest(path) == f.Sha256;
        }

        /// The same file in the player's own OptiScaler folder, which saves a download.
        static string Near(NvFile f) { return Path.Combine(Paths.Bin, "OptiScaler", f.Name); }

        /// What there is to download, in MB.
        public static long DownloadMb()
        {
            long n = 0;
            foreach (NvFile f in All) if (!Right(f.Target, f) && !Right(Near(f), f)) n += f.Size;
            return (n + 999999) / 1000000;
        }

        public static void Fetch(int rtx, Action<string, int> progress)
        {
            ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12;
            long total = 0, done = 0;
            foreach (NvFile f in All) total += f.Size;
            Directory.CreateDirectory(Engine.MfgFolder);
            // All of them are here and right before anything beside larp.exe is touched.
            var ready = new List<NvFile>();
            try
            {
                foreach (NvFile f in All)
                {
                    progress(f.Name, (int)(done * 100 / total));
                    if (!Right(f.Target, f))
                    {
                        string temp = Temp(f);
                        ready.Add(f);
                        if (Right(Near(f), f)) File.Copy(Near(f), temp, true);
                        else
                        {
                            WebRequest q = WebRequest.Create((f == Main ? DllBase : IntelBase) + f.Name);
                            q.Timeout = 30000;
                            var h = q as HttpWebRequest;
                            if (h != null) { h.UserAgent = "Visix"; h.ReadWriteTimeout = 30000; }
                            using (WebResponse r = q.GetResponse())
                            using (Stream s = r.GetResponseStream()) Nvidia.Save(s, temp, f, done, total, progress);
                        }
                        if (!Right(temp, f)) throw new InvalidDataException(Say.S("web.wrong", f.Name));
                    }
                    done += f.Size;
                }
                foreach (NvFile f in ready)
                {
                    // Another version of the player's own is put aside and comes back with Remove.
                    if (File.Exists(f.Target))
                    {
                        if (f == Main || File.Exists(f.Target + Aside)) File.Delete(f.Target);
                        else File.Move(f.Target, f.Target + Aside);
                    }
                    if (f != Main) File.AppendAllText(Placed, f.Name + "\r\n");
                    else Choose(rtx);
                    File.Move(Temp(f), f.Target);
                }
                SyncForHustler();
                progress("XeMFG", 100);
            }
            finally { foreach (NvFile f in ready) if (File.Exists(Temp(f))) File.Delete(Temp(f)); }
        }

        /// Places XeMFG's Intel DLLs and settings beside darner.exe so Hustler finds them too.
        public static void SyncForHustler()
        {
            if (!Installed || !Directory.Exists(Native.Root)) return;
            var placed = File.Exists(HustlerPlaced) ? new List<string>(File.ReadAllLines(HustlerPlaced)) : new List<string>();
            bool changed = false;
            foreach (NvFile f in All)
            {
                if (f == Main || !File.Exists(f.Target)) continue;
                string dst = Path.Combine(Native.Root, f.Name);
                if (!Right(dst, f))
                {
                    if (File.Exists(dst) && !placed.Contains(f.Name) && !File.Exists(dst + Aside)) File.Move(dst, dst + Aside);
                    File.Copy(f.Target, dst, true);
                    if (!placed.Contains(f.Name)) { placed.Add(f.Name); changed = true; }
                }
            }
            foreach (string ini in new[] { Settings, CoreSettings })
            {
                if (!File.Exists(ini)) continue;
                string name = Path.GetFileName(ini), dst = Path.Combine(Native.Root, name);
                if (!File.Exists(dst))
                {
                    File.Copy(ini, dst, false);
                    if (!placed.Contains(name)) { placed.Add(name); changed = true; }
                }
            }
            if (changed) File.WriteAllLines(HustlerPlaced, placed.ToArray());
        }

        static string Temp(NvFile f) { return Path.Combine(Engine.MfgFolder, f.Name + ".indiriliyor"); }

        /// Its first settings; what the player chose in its panel later stays.
        static void Choose(int rtx)
        {
            if (Ini.Get(Settings, "Selected") == null) Ini.Set(Settings, "Backend", "Selected", "DLSSG");
            if (Ini.Get(Settings, "XmxGenerator") == null) Ini.Set(Settings, "DLSSG", "XmxGenerator", "1");
            // RTX 20 and 30 need it in place before Streamline starts; it asks for that itself, one start late.
            if ((rtx == 20 || rtx == 30) && Ini.Get(CoreSettings, "EarlyLoad") == null) Ini.Set(CoreSettings, "MFGUNLOCK", "EarlyLoad", "1");
        }

        public static void Remove()
        {
            if (File.Exists(Dll)) File.Delete(Dll);
            if (File.Exists(HustlerPlaced))
            {
                foreach (string name in File.ReadAllLines(HustlerPlaced))
                {
                    if (string.IsNullOrEmpty(name)) continue;
                    string dst = Path.Combine(Native.Root, name);
                    if (File.Exists(dst)) File.Delete(dst);
                    if (File.Exists(dst + Aside) && !File.Exists(dst)) File.Move(dst + Aside, dst);
                }
                File.Delete(HustlerPlaced);
            }
            if (!File.Exists(Placed)) return;
            var names = new List<string>(File.ReadAllLines(Placed));
            foreach (NvFile f in All)
            {
                if (f == Main || !names.Contains(f.Name)) continue;
                if (Right(f.Target, f)) File.Delete(f.Target);
                if (File.Exists(f.Target + Aside) && !File.Exists(f.Target)) File.Move(f.Target + Aside, f.Target);
            }
            File.Delete(Placed);
        }
    }

    /// Faster Ray Reconstruction (RTX 20-50) and Super Resolution (RTX 20/30): DLSSG for SM86 (sdli1995, MIT)
    /// runs NVIDIA's models in INT8/Mixed precision. Not in the package: its author's release is taken when the
    /// player asks, and only the version below. Loaded before NVIDIA's files (LARP_SM86_DLL / DARNER_SM86_DLL).
    static class Sm86
    {
        public const string Page = "https://github.com/sdli1995/dlssg_for_sm86";
        public static string Base = Page + "/releases/download/0.4.3-bugfix2/";
        public static NvFile Zip = new NvFile("sm86.part", "dlssg-release-0.4.3-bugfix2-x64.zip", 145644848, "032735c063d372d52961ca4583d449fa2f800be74d5d6373da3ee9b574bc0860", false);
        /// Its author's least: 580.
        public const int LeastDriver = 58000;

        public static string Folder { get { return Path.Combine(Paths.Bin, "sm86"); } }
        static string Part { get { return Path.Combine(Paths.Bin, "sm86.part"); } }
        public static string Dll { get { return Path.Combine(Folder, "version.dll"); } }
        public static string Settings { get { return Path.Combine(Folder, "dlssg_sm86.ini"); } }
        public static bool Installed { get { return File.Exists(Dll) && File.Exists(Settings); } }

        /// Supported on RTX 20/30/40/50 (v0.4.0+), never beside MFG Unlocker or XeMFG.
        public static bool Used(int rtx) { return rtx >= 20 && Installed && !MfgUnlocker.Installed && !Xemfg.Installed; }

        const string First = "; Written by the Visix launcher. Off | Auto-INT8 (precise) | Auto-PERF (faster)\r\n; Off | Mixed (precise) | Performance (faster)\r\n" +
            "[General]\r\nEnabled=0\r\n\r\n[SuperResolution]\r\nMode=Auto-INT8\r\n\r\n[RayReconstruction]\r\nMode=Mixed\r\n\r\n[Logging]\r\nLevel=1\r\nDirectory=dlssg_sm86\\logs\r\n";

        public static void Fetch(Action<string, int> progress)
        {
            ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12;
            if (Directory.Exists(Part)) Directory.Delete(Part, true);
            Directory.CreateDirectory(Part);
            try
            {
                WebRequest q = WebRequest.Create(Base + Zip.Name);
                q.Timeout = 30000;
                var h = q as HttpWebRequest;
                if (h != null) { h.UserAgent = "Visix"; h.ReadWriteTimeout = 30000; }
                using (WebResponse r = q.GetResponse())
                using (Stream s = r.GetResponseStream()) Nvidia.Save(s, Zip.Target, Zip, 0, Zip.Size, progress);
                if (Nvidia.Digest(Zip.Target) != Zip.Sha256) throw new InvalidDataException(Say.S("web.wrong", Zip.Name));
                string made = Path.Combine(Part, "x");
                using (ZipArchive a = ZipFile.OpenRead(Zip.Target))
                    foreach (ZipArchiveEntry e in a.Entries)
                    {
                        string name = e.FullName.Replace('\\', '/');
                        bool ours = name == "version.dll" || name == "LICENSE.md" || name == "THIRD_PARTY_NOTICES.txt" || name.StartsWith("dlssg_sm86/", StringComparison.Ordinal);
                        if (!ours || name.EndsWith("/", StringComparison.Ordinal) || name.Contains("..") || name.Contains(":")) continue;
                        string to = Path.Combine(made, name.Replace('/', '\\'));
                        Directory.CreateDirectory(Path.GetDirectoryName(to));
                        e.ExtractToFile(to);
                    }
                File.WriteAllText(Path.Combine(made, "dlssg_sm86.ini"), First, new UTF8Encoding(false));
                if (!File.Exists(Path.Combine(made, "version.dll"))) throw new InvalidDataException(Say.S("web.wrong", Zip.Name));
                Remove();
                Directory.Move(made, Folder);
            }
            finally { try { Directory.Delete(Part, true); } catch (IOException) { } catch (UnauthorizedAccessException) { } }
        }

        public static void Remove() { if (Directory.Exists(Folder)) Directory.Delete(Folder, true); }
    }

    /// Player-supplied DLSS 5 Neural Rendering library (`nvngx_dlssnr.dll`), placed in `bin\dlss\`
    /// so Visix Hustler loads it automatically and exposes all tuning controls in F10 > DLSS 5.
    static class Dlss5
    {
        public const string FileName = "nvngx_dlssnr.dll";
        public static string Target { get { return Path.Combine(Paths.Bin, "dlss", FileName); } }
        public static bool Installed { get { var i = new FileInfo(Target); return i.Exists && i.Length > 0; } }

        public static bool IsNamed(string path)
        {
            return !string.IsNullOrEmpty(path) && File.Exists(path) &&
                string.Equals(Path.GetFileName(path), FileName, StringComparison.OrdinalIgnoreCase);
        }

        public static bool Valid(string path)
        {
            if (!IsNamed(path)) return false;
            var info = new FileInfo(path);
            if (info.Length < 1024 * 1024) return false;
            byte[] head = new byte[2];
            using (FileStream s = File.OpenRead(path))
                return s.Read(head, 0, 2) == 2 && head[0] == 'M' && head[1] == 'Z';
        }

        public static void Install(string source)
        {
            if (!Valid(source)) throw new InvalidDataException(Say.S("dlss5.bad"));
            Directory.CreateDirectory(Path.GetDirectoryName(Target));
            if (!string.Equals(Path.GetFullPath(source), Path.GetFullPath(Target), StringComparison.OrdinalIgnoreCase))
                File.Copy(source, Target, true);
        }

        public static void Remove() { if (File.Exists(Target)) File.Delete(Target); }
    }

    /// Where the cache is: beside this program, or in a VisixCache folder where the player wants it.
    static class CacheFolder
    {
        public const string Name = "VisixCache";

        /// The folder of its own inside the one chosen, so that it never mixes with other files.
        public static string In(string chosen)
        {
            string full = Path.GetFullPath(chosen);
            if (full.Length > 3) full = full.TrimEnd('\\');
            return string.Equals(Path.GetFileName(full), Name, StringComparison.OrdinalIgnoreCase) ? full : Path.Combine(full, Name);
        }

        static bool Under(string inner, string outer)
        {
            return (inner.TrimEnd('\\') + "\\").StartsWith(outer.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase);
        }

        /// Why the cache cannot be there; null if it can.
        public static string Problem(string from, string to)
        {
            if (Under(to, from) || Under(from, to)) return Say.S("cache.inside");
            try
            {
                var d = new DriveInfo(Path.GetPathRoot(to));
                // (Files over 4 GB do not fit on FAT32.)
                if (d.DriveType == DriveType.Network || d.DriveType == DriveType.CDRom || !d.IsReady || d.DriveFormat.StartsWith("FAT", StringComparison.OrdinalIgnoreCase)) return Say.S("cache.drive");
            }
            catch (Exception) { return Say.S("cache.drive"); }
            for (string p = to; !string.IsNullOrEmpty(p); p = Path.GetDirectoryName(p))
                if (File.Exists(Path.Combine(p, ".larp-root"))) return Say.S("in.source", p);
            try
            {
                Directory.CreateDirectory(to);
                string t = Path.Combine(to, "visix-test.tmp");
                File.WriteAllText(t, "");
                File.Delete(t);
            }
            catch (Exception e) { return Say.S("write.failed") + "\n\n" + e.Message; }
            return null;
        }

        public static bool Holds(string dir)
        {
            if (!Directory.Exists(dir)) return false;
            foreach (string f in Directory.EnumerateFiles(dir, "*", SearchOption.AllDirectories)) return true;
            return false;
        }

        public static void Use(string to)
        {
            if (string.Equals(to, Paths.DefaultCache, StringComparison.OrdinalIgnoreCase)) File.Delete(Paths.CacheDirFile);
            else File.WriteAllText(Paths.CacheDirFile, to, new UTF8Encoding(false));
        }

        /// The files of the cache with their sizes, by their names in it.
        public static Dictionary<string, long> Files(string dir)
        {
            var all = new Dictionary<string, long>(StringComparer.OrdinalIgnoreCase);
            if (Directory.Exists(dir))
                foreach (FileInfo f in new DirectoryInfo(dir).EnumerateFiles("*", SearchOption.AllDirectories)) all[f.FullName.Substring(dir.TrimEnd('\\').Length + 1)] = f.Length;
            return all;
        }

        /// Copies the cache into the empty folder `to` and uses it there; the old one stays. What was copied.
        public static Dictionary<string, long> Copy(string from, string to, Action<int> progress)
        {
            Dictionary<string, long> files = Files(from);
            long total = 0, done = 0;
            foreach (long n in files.Values) total += n;
            long free = new DriveInfo(Path.GetPathRoot(to)).AvailableFreeSpace;
            if (free < total + (2L << 30)) throw new IOException(Say.S("cache.room", (total >> 30) + 3, free >> 30));
            // Under another name until all of it is there: a copy broken off is never taken for a cache.
            string part = to + ".part";
            if (Directory.Exists(part)) Directory.Delete(part, true);
            var b = new byte[1 << 20];
            int last = -1;
            try
            {
                Directory.CreateDirectory(part);
                foreach (KeyValuePair<string, long> f in files)
                {
                    string old = Path.Combine(from, f.Key), made = Path.Combine(part, f.Key);
                    Directory.CreateDirectory(Path.GetDirectoryName(made));
                    long got = 0;
                    using (FileStream i = File.OpenRead(old))
                    using (FileStream o = File.Create(made))
                        for (int n; (n = i.Read(b, 0, b.Length)) > 0; )
                        {
                            o.Write(b, 0, n); got += n; done += n;
                            int pct = total == 0 ? 100 : (int)(done * 100 / total);
                            if (pct != last) { last = pct; progress(pct); }
                        }
                    if (got != f.Value) throw new IOException(old);
                    File.SetLastWriteTimeUtc(made, File.GetLastWriteTimeUtc(old));
                }
                Empty(to);
                Directory.Move(part, to);
            }
            catch (Exception)
            {
                try { if (Directory.Exists(part)) Directory.Delete(part, true); } catch (Exception) { }
                throw;
            }
            Use(to);
            return files;
        }

        /// The old cache, once the player says so: only the files that were copied, and folders left empty.
        public static void Drop(string from, Dictionary<string, long> copied)
        {
            foreach (KeyValuePair<string, long> f in copied)
            {
                var old = new FileInfo(Path.Combine(from, f.Key));
                if (old.Exists && old.Length == f.Value) old.Delete();
            }
            Empty(from);
        }

        /// Takes away the folders without a file, `dir` with them if nothing is in it.
        static void Empty(string dir)
        {
            if (!Directory.Exists(dir)) return;
            foreach (string d in Directory.GetDirectories(dir)) Empty(d);
            if (Directory.GetFileSystemEntries(dir).Length == 0) Directory.Delete(dir);
        }
    }

    /// The photos of the game's phone and of its photo studio, of both programs. They are only read.
    static class Photos
    {
        public class Item
        {
            public string Path;
            public bool Phone;
            public DateTime Taken;
            /// A name for a copy of it.
            public string Name { get { return Phone ? "Visix_phone_" + Taken.ToString("yyyy-MM-dd_HH-mm-ss") + ".jpg" : System.IO.Path.GetFileName(Path); } }
        }

        /// The phone keeps each photo twice, GA4* and a square one for its list, GA8*.
        static readonly Regex Phone = new Regex(@"^GA4\d+_-?\d+$", RegexOptions.IgnoreCase);

        public static List<Item> All(bool phone)
        {
            var all = new List<Item>();
            string[] dirs = phone ? new[] { Path.Combine(Paths.Data, Paths.TitleId, "storage"), Path.Combine(Native.Folder, "storage") }
                : new[] { Paths.Shots, Path.Combine(Native.Root, "screenshots") };
            foreach (string dir in dirs)
                try
                {
                    if (!Directory.Exists(dir)) continue;
                    foreach (FileInfo f in new DirectoryInfo(dir).GetFiles(phone ? "GA4*" : "*.png"))
                        if (!phone || Phone.IsMatch(f.Name)) all.Add(new Item { Path = f.FullName, Phone = phone, Taken = f.LastWriteTime });
                }
                catch (IOException) { }
                catch (UnauthorizedAccessException) { }
            all.Sort(delegate(Item a, Item b) { return b.Taken.CompareTo(a.Taken); });
            return all;
        }

        /// The picture's own bytes: a phone photo's are a JPEG between what the game writes around it. Null: none in it.
        public static byte[] Bytes(Item i)
        {
            byte[] b;
            using (var f = new FileStream(i.Path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
            {
                if (f.Length > 256 << 20) return null;
                b = new byte[f.Length];
                for (int at = 0, n; at < b.Length && (n = f.Read(b, at, b.Length - at)) > 0; ) at += n;
            }
            return i.Phone ? Jpeg(b) : b;
        }

        public static byte[] Jpeg(byte[] b)
        {
            int from = 0, to = b.Length - 2;
            while (from + 2 < b.Length && !(b[from] == 0xff && b[from + 1] == 0xd8 && b[from + 2] == 0xff)) from++;
            if (from + 2 >= b.Length) return null;
            while (to > from && !(b[to] == 0xff && b[to + 1] == 0xd9)) to--;
            if (to <= from) return null;
            var j = new byte[to + 2 - from];
            Array.Copy(b, from, j, 0, j.Length);
            return j;
        }

        /// The picture, or null if it cannot be read (one the game is writing now).
        public static Bitmap Picture(Item i)
        {
            try
            {
                byte[] b = Bytes(i);
                if (b == null) return null;
                using (var m = new MemoryStream(b))
                using (Image p = Image.FromStream(m)) return new Bitmap(p);
            }
            catch (Exception) { return null; }
        }

        /// Copies them into `dir` under names that are not taken there; how many.
        public static int Copy(List<Item> items, string dir)
        {
            int done = 0;
            foreach (Item i in items)
            {
                byte[] b = Bytes(i);
                if (b == null) continue;
                string name = Path.GetFileNameWithoutExtension(i.Name), end = Path.GetExtension(i.Name), to = Path.Combine(dir, name + end);
                for (int n = 2; File.Exists(to); n++) to = Path.Combine(dir, name + "_" + n + end);
                File.WriteAllBytes(to, b);
                File.SetLastWriteTime(to, i.Taken);
                done++;
            }
            return done;
        }
    }

    /// The game's saves of this folder, and bringing them in from another build of the
    /// layer: they all keep them the same way, `saves\<user>\<...7952987a>\<container>\v<N>\manifest`,
    /// and beside `saves` the game's own small files in `storage`.
    static class Saves
    {
        /// The user the layer signs in; saves of another number would not be seen.
        const string User = "0009000000000001";
        static readonly Regex UserName = new Regex("^[0-9a-fA-F]{16}$"), Version = new Regex(@"^v\d+$");
        static readonly Regex InZip = new Regex(@"^((?:.*/)?)([0-9a-fA-F]{16})/[^/]*7952987[aA]/[^/]+/v\d+/manifest$");
        const long Most = 4L << 30;
        const int MostEntries = 200000;

        /// Of the program chosen in the window.
        static string Data { get { return Native.Chosen ? Native.Data : Paths.Data; } }
        public static string Folder { get { return Path.Combine(Data, Paths.TitleId); } }

        /// Saves found somewhere: the folder of users, or the zip they are in.
        public class Found
        {
            public string Dir, Zip, Base, User;
            /// Containers, and those of them that are saves (the rest: settings and the like).
            public int Count, Slots;
            public DateTime Last;
            public string Where { get { return Zip ?? Dir; } }
        }

        static string[] Dirs(string dir)
        {
            try
            {
                return Array.FindAll(Directory.GetDirectories(dir), delegate(string d) {
                    return (File.GetAttributes(d) & FileAttributes.ReparsePoint) == 0;
                });
            }
            catch (Exception) { return new string[0]; }
        }

        /// The saves in a folder of users: of ours if it is there, else of the one played last.
        public static Found In(string dir)
        {
            Found best = null;
            foreach (string user in Dirs(dir))
            {
                if (!UserName.IsMatch(Path.GetFileName(user))) continue;
                var f = new Found { Dir = dir, User = Path.GetFileName(user) };
                foreach (string service in Dirs(user))
                {
                    if (!service.EndsWith(Paths.TitleId, StringComparison.OrdinalIgnoreCase)) continue;
                    foreach (string container in Dirs(service))
                    {
                        bool any = false;
                        foreach (string v in Dirs(container))
                        {
                            string m = Path.Combine(v, "manifest");
                            if (!Version.IsMatch(Path.GetFileName(v)) || !File.Exists(m)) continue;
                            any = true;
                            DateTime t = File.GetLastWriteTime(m);
                            if (t > f.Last) f.Last = t;
                        }
                        if (any) { f.Count++; if (Path.GetFileName(container).StartsWith("SARC", StringComparison.OrdinalIgnoreCase)) f.Slots++; }
                    }
                }
                if (f.Count > 0 && Better(f, best)) best = f;
            }
            return best;
        }

        static bool Better(Found f, Found best)
        {
            if (best == null || best.User == f.User) return best == null || f.Last > best.Last;
            return f.User == User || best.User != User && f.Last > best.Last;
        }

        public static Found Ours() { return In(Path.Combine(Folder, "saves")); }
        public static Found Visix() { return In(Path.Combine(Paths.Data, Paths.TitleId, "saves")); }

        /// The saves a dropped folder, zip or file belongs to or holds; none if null.
        public static Found Find(string item)
        {
            if (File.Exists(item) && item.EndsWith(".zip", StringComparison.OrdinalIgnoreCase)) return FindInZip(item);
            string start = Directory.Exists(item) ? item : Path.GetDirectoryName(item);
            // A piece of the saves themselves: up to the folder of users.
            string up = start;
            for (int i = 0; i < 7 && up != null; i++, up = Path.GetDirectoryName(up))
            {
                Found f = In(up) ?? In(Path.Combine(up, "saves"));
                if (f != null) return f;
            }
            // Else down, the newest found.
            Found best = null;
            var next = new Queue<KeyValuePair<string, int>>();
            next.Enqueue(new KeyValuePair<string, int>(start, 0));
            for (int seen = 0; next.Count > 0 && seen < 20000; seen++)
            {
                KeyValuePair<string, int> d = next.Dequeue();
                Found f = In(d.Key);
                if (f != null) { if (best == null || f.Last > best.Last) best = f; continue; }
                if (d.Value < 7) foreach (string s in Dirs(d.Key)) next.Enqueue(new KeyValuePair<string, int>(s, d.Value + 1));
            }
            return best;
        }

        static Found FindInZip(string zip)
        {
            using (ZipArchive a = ZipFile.OpenRead(zip))
            {
                if (a.Entries.Count > MostEntries) throw new InvalidDataException(Say.S("save.big"));
                var all = new Dictionary<string, Found>();
                var containers = new Dictionary<string, bool>();
                foreach (ZipArchiveEntry e in a.Entries)
                {
                    string name = e.FullName.Replace('\\', '/');
                    Match m = InZip.Match(name);
                    if (!m.Success) continue;
                    string key = m.Groups[1].Value + m.Groups[2].Value;
                    Found f;
                    if (!all.TryGetValue(key, out f))
                        all[key] = f = new Found { Zip = zip, Base = m.Groups[1].Value, User = m.Groups[2].Value };
                    string container = name.Substring(0, name.LastIndexOf("/v", StringComparison.Ordinal));
                    if (!containers.ContainsKey(container)) { containers[container] = true; f.Count++; if (container.Substring(container.LastIndexOf('/') + 1).StartsWith("SARC", StringComparison.OrdinalIgnoreCase)) f.Slots++; }
                    DateTime t = e.LastWriteTime.LocalDateTime;
                    if (t > f.Last) f.Last = t;
                }
                Found best = null;
                foreach (Found f in all.Values)
                    if (best == null || (f.Base == best.Base ? Better(f, best) : f.Last > best.Last)) best = f;
                return best;
            }
        }

        /// Other builds' usual places, the newest saves there.
        public static Found Known(string local)
        {
            Found best = null;
            foreach (string d in Dirs(local))
            {
                var places = new List<string> { d };
                places.AddRange(Dirs(d));
                foreach (string p in places)
                    foreach (string t in new[] { Path.Combine(p, Paths.TitleId, "saves"), Path.Combine(p, "data", Paths.TitleId, "saves") })
                    {
                        Found f = Directory.Exists(t) ? In(t) : null;
                        if (f != null && !Same(f) && (best == null || f.Last > best.Last)) best = f;
                    }
            }
            return best;
        }

        /// Whether they are the ones already in use here.
        public static bool Same(Found f)
        {
            return f.Dir != null && string.Equals(Path.GetFullPath(f.Dir).TrimEnd('\\'), Path.GetFullPath(Path.Combine(Folder, "saves")), StringComparison.OrdinalIgnoreCase);
        }

        /// Puts them in place. What was there is moved to a folder of its own first, whose
        /// path is returned (null: there was nothing). Whatever fails, the old saves stay.
        public static string Install(Found f) { return Install(f, Data); }

        /// The same into another program's data folder.
        public static string Install(Found f, string data)
        {
            string Folder = Path.Combine(data, Paths.TitleId), Backups = Path.Combine(data, "save-backups");
            string stamp = DateTime.Now.ToString("yyyyMMdd-HHmmss");
            // The name short: the paths under it must stay below 260 signs, as those of the title's folder do.
            string temp = Path.Combine(data, "~new"), backup = Path.Combine(Backups, stamp);
            for (int i = 2; Directory.Exists(temp); i++) temp = Path.Combine(data, "~new" + i);
            for (int i = 2; Directory.Exists(backup); i++) backup = Path.Combine(Backups, stamp + "-" + i);
            var moved = new List<string>();
            var placed = new List<string>();
            try
            {
                string saves = Path.Combine(temp, "saves"), storage = Path.Combine(temp, "storage");
                if (f.Zip != null) Unpack(f, saves, storage);
                else
                {
                    Copy(Path.Combine(f.Dir, f.User), Path.Combine(saves, User));
                    string beside = Path.Combine(Path.GetDirectoryName(Path.GetFullPath(f.Dir).TrimEnd('\\')) ?? "", "storage");
                    if (Path.GetFileName(f.Dir.TrimEnd('\\')).Equals("saves", StringComparison.OrdinalIgnoreCase) && Directory.Exists(beside)) Copy(beside, storage);
                }
                Found got = In(saves);
                if (got == null || got.Count != f.Count) throw new InvalidDataException(Say.S("save.bad"));
                Directory.CreateDirectory(Folder);
                foreach (string part in new[] { "saves", "storage" })
                {
                    string from = Path.Combine(temp, part), to = Path.Combine(Folder, part);
                    if (!Directory.Exists(from)) continue;
                    if (Directory.Exists(to))
                    {
                        Directory.CreateDirectory(backup);
                        Directory.Move(to, Path.Combine(backup, part));
                        moved.Add(part);
                    }
                    Directory.Move(from, to);
                    placed.Add(part);
                }
            }
            catch (Exception)
            {
                foreach (string part in placed) Directory.Move(Path.Combine(Folder, part), Path.Combine(temp, part));
                foreach (string part in moved) Directory.Move(Path.Combine(backup, part), Path.Combine(Folder, part));
                throw;
            }
            finally
            {
                // Only what this call made.
                try { if (Directory.Exists(temp)) Directory.Delete(temp, true); } catch (Exception) { }
            }
            return moved.Count > 0 ? backup : null;
        }

        /// Before a start with mods, once a day: the saves of the program chosen, copied to save-backups. Null: nothing to copy, or done today.
        public static string KeepBeforeMods()
        {
            string to = Path.Combine(Data, "save-backups", DateTime.Now.ToString("yyyyMMdd") + "-mods");
            if (Ours() == null || Directory.Exists(to)) return null;
            // Copied under a short name, for the 260 signs of a path, and then moved: a folder of that name is whole.
            string temp = Path.Combine(Data, "~mods");
            for (int i = 2; Directory.Exists(temp); i++) temp = Path.Combine(Data, "~mods" + i);
            try
            {
                foreach (string part in new[] { "saves", "storage" })
                    if (Directory.Exists(Path.Combine(Folder, part))) Copy(Path.Combine(Folder, part), Path.Combine(temp, part));
                Directory.CreateDirectory(Path.GetDirectoryName(to));
                Directory.Move(temp, to);
            }
            finally
            {
                // Only what this call made.
                try { if (Directory.Exists(temp)) Directory.Delete(temp, true); } catch (Exception) { }
            }
            return to;
        }

        static void Copy(string from, string to)
        {
            Directory.CreateDirectory(to);
            foreach (string f in Directory.GetFiles(from)) File.Copy(f, Path.Combine(to, Path.GetFileName(f)));
            foreach (string d in Directory.GetDirectories(from))
                if ((File.GetAttributes(d) & FileAttributes.ReparsePoint) == 0) Copy(d, Path.Combine(to, Path.GetFileName(d)));
        }

        static void Unpack(Found f, string saves, string storage)
        {
            string user = f.Base + f.User + "/";
            string beside = f.Base.EndsWith("saves/", StringComparison.OrdinalIgnoreCase) ? f.Base.Substring(0, f.Base.Length - 6) + "storage/" : null;
            long total = 0;
            var b = new byte[1 << 16];
            using (ZipArchive a = ZipFile.OpenRead(f.Zip))
                foreach (ZipArchiveEntry e in a.Entries)
                {
                    string name = e.FullName.Replace('\\', '/'), root, rest;
                    if (name.EndsWith("/")) continue;
                    if (name.StartsWith(user, StringComparison.Ordinal)) { root = Path.Combine(saves, User); rest = name.Substring(user.Length); }
                    else if (beside != null && name.StartsWith(beside, StringComparison.OrdinalIgnoreCase)) { root = storage; rest = name.Substring(beside.Length); }
                    else continue;
                    foreach (string part in rest.Split('/'))
                        if (part.Trim(' ', '.') == "" || part.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0) throw new InvalidDataException(Say.S("save.bad"));
                    string to = Path.GetFullPath(Path.Combine(root, rest.Replace('/', '\\')));
                    if (!to.StartsWith(Path.GetFullPath(root) + "\\", StringComparison.OrdinalIgnoreCase)) throw new InvalidDataException(Say.S("save.bad"));
                    Directory.CreateDirectory(Path.GetDirectoryName(to));
                    using (Stream s = e.Open())
                    using (var o = new FileStream(to, FileMode.CreateNew))
                        for (int n; (n = s.Read(b, 0, b.Length)) > 0; o.Write(b, 0, n))
                            if ((total += n) > Most) throw new InvalidDataException(Say.S("save.big"));
                }
        }
    }

    /// What Visix advises for a card: a choice of the player's own, never a default.
    static class Advice
    {
        public static string Console(Machine pc) { return pc.VramMb > 0 && pc.VramMb < 7000 ? "series-s" : "series-x"; }

        public static Dictionary<string, string> For(Machine pc, string screen)
        {
            bool small = pc.VramMb < 7000, big = pc.VramMb >= 11000;
            var r = new Dictionary<string, string>();
            r["resolution"] = small ? "1920x1080" : screen;
            r["upscaler"] = pc.RtxSeries > 0 ? "dlss" : "fsr";
            r["upscaler_mode"] = small ? "performance" : big ? "quality" : "balanced";
            // Made frames need a good rate of the game's own first, and memory of the card.
            r["frame_generation"] = "off";
            r["frame_generator"] = Engine.Generator(pc.RtxSeries);
            // M and L cost RTX 20 and 30 much more: those cards have no FP8.
            r["LARP_DLSS_PRESET"] = pc.RtxSeries == 20 || pc.RtxSeries == 30 ? "K" : "M";
            r["frame_rate"] = small ? "default" : "60";
            r["texture_detail"] = small ? "1 level down" : "default";
            r["texture_filtering"] = "16x";
            foreach (string k in new[] { "full_reflections", "ray_reconstruction", "reflection_clarity", "reflex", "reflex2", "present_queue", "nvapi_cvv",
                // (Sharpening 0.2, no heat haze, the rain and the weather fix.)
                "upscaler_sharpening", "heat_haze", "rain_fix", "weather_fix", "lamp_shadows", "steady_light" }) r[k] = "default";
            r["stream_budget"] = r["card_budget"] = "";
            return r;
        }
    }

    /// What each console has (consoles.txt, the F10 menu's own table), and the presets made of it.
    static class Consoles
    {
        public const int S = 0, X = 1, Pro = 2;
        public class Row { public string Key, Kind; public string[] Cells; }
        public static readonly List<Row> Rows = Read();

        static List<Row> Read()
        {
            var rows = new List<Row>();
            using (var r = new StreamReader(Assembly.GetExecutingAssembly().GetManifestResourceStream("consoles.txt"), Encoding.UTF8))
                for (string l; (l = r.ReadLine()) != null; )
                {
                    string[] p = l.Split('\t');
                    if (p.Length == 5 && l[0] != '#') rows.Add(new Row { Key = p[0], Kind = p[1], Cells = new[] { p[2], p[3], p[4] } });
                }
            return rows;
        }

        public static Row Of(string key) { return Rows.Find(delegate(Row r) { return r.Key == key; }); }

        public static int Index(string console) { return console == "series-s" ? S : X; }

        public static readonly string[] Presets = { "series-s", "series-x", "ps5-pro", "custom" };

        public static string Name(string preset)
        {
            switch (preset)
            {
                case "series-s": return "Xbox Series S";
                case "series-x": return "Xbox Series X";
                case "ps5-pro": return "PS5 Pro (by feroz)";
            }
            return Say.Menu("look.preset.custom");
        }

        /// The console a preset runs as.
        public static string Runs(string preset) { return preset == "series-s" ? preset : "series-x"; }

        /// What a preset writes for a row: "default", or a value.
        public static string Wants(string preset, Row r)
        {
            if (preset != "ps5-pro" && (r.Kind == "game" || r.Kind == "own")) return "default";
            string cell = r.Cells[Array.IndexOf(Presets, preset)];
            return cell == "-" || cell == "=" || cell == "?" ? "default" : cell;
        }

        /// The preset the options are: the one whose values they have.
        public static string Active(Dictionary<string, Option> options, string console, Func<Option, string> value, Func<Option, bool> fixedOne)
        {
            foreach (string p in Presets)
                if (p != "custom" && Runs(p) == console && Rows.TrueForAll(delegate(Row r) {
                    Option o;
                    if (r.Kind == "size" || r.Kind == "menu" || r.Kind == "label" || !options.TryGetValue(r.Key, out o) || fixedOne(o)) return true;
                    string now = value(o), want = Wants(p, r);
                    if (now == want || r.Key == "upscaler" && want == "default" && (now == "dlss" || now == "fsr")) return true;
                    string has = o.Stands(want, console);
                    return has != null && has == o.Stands(now, console);
                })) return p;
            return "custom";
        }

        static string OwnFile { get { return Path.Combine(Path.GetDirectoryName(Paths.SettingsIni), "custom_preset.ini"); } }

        /// Every value a preset may change, as it is, for the file the F10 menu reads too.
        public static string OwnText(Dictionary<string, Option> options, string console, Func<Option, string> value)
        {
            var t = new StringBuilder("# The player's own values, put aside when a console's preset was chosen (F10 and the launcher).\nconsole = " + console + "\n");
            Option o;
            foreach (Row r in Rows)
                if (r.Kind != "label" && options.TryGetValue(r.Key, out o)) t.Append(r.Key + " = " + value(o) + "\n");
            return t.ToString();
        }

        /// The player's own values put aside, the ones put aside before kept once more.
        public static void PutAside(string text)
        {
            if (File.Exists(OwnFile))
            {
                if (File.ReadAllText(OwnFile, Encoding.UTF8) == text) return;
                File.Copy(OwnFile, OwnFile + ".before", true);
            }
            Directory.CreateDirectory(Path.GetDirectoryName(OwnFile));
            File.WriteAllText(OwnFile + ".yeni", text, new UTF8Encoding(false));
            if (File.Exists(OwnFile)) File.Replace(OwnFile + ".yeni", OwnFile, null); else File.Move(OwnFile + ".yeni", OwnFile);
        }

        /// Every key a preset sets and its value, "console" first; for "custom" the player's own
        /// (`aside`, or else the file's). Null while there are none.
        public static List<KeyValuePair<string, string>> Values(string preset, string aside)
        {
            var r = new List<KeyValuePair<string, string>>();
            if (preset != "custom")
            {
                r.Add(new KeyValuePair<string, string>("console", Runs(preset)));
                foreach (Row row in Rows)
                {
                    string v = Wants(preset, row);
                    // A window option no console says anything of stays the player's.
                    if (row.Kind != "label" && !(row.Kind == "menu" && v == "default")) r.Add(new KeyValuePair<string, string>(row.Key, v));
                }
                return r;
            }
            if (aside == null) { if (!File.Exists(OwnFile)) return null; aside = File.ReadAllText(OwnFile, Encoding.UTF8); }
            foreach (string l in aside.Split('\n'))
            {
                int at = l.IndexOf(" = ");
                if (at > 0 && l[0] != '#') r.Add(new KeyValuePair<string, string>(l.Substring(0, at), l.Substring(at + 3).Trim()));
            }
            return r;
        }
    }

    /// One option of the game's F10 menu.
    class Option
    {
        /// Whose defaults are shown: the console chosen, and the card.
        public static string Console = "series-x";
        public static int Rtx;
        public static long VramMb;

        public string Store, Key, Label, About, Default, First;
        /// Of Visix Hustler's menu, with files of its own.
        public bool Hustler;
        public List<Choice> Values = new List<Choice>();

        /// Of the layer's settings file; the rest are of the menu's and controls.ini.
        bool Own { get { return Store == "picture" || Store == "untested"; } }

        /// One of the game's own settings; the rest are the layer's.
        bool Games { get { return Default.StartsWith("game"); } }

        /// Its name in what the game wrote down and in the table of the consoles ("game:name" where it is another).
        string Known { get { return Default.StartsWith("game:") ? Default.Substring(5) : Key; } }

        /// The value the option has on Series S or Series X, or null where that is not known or no
        /// console has the option. The game writes its own down at each start.
        string OnConsole(int console)
        {
            string v = Games ? Ini.Get(Path.Combine(Path.GetDirectoryName(Paths.SettingsIni), "defaults_series-" + "sx"[console] + ".ini"), Known) : null;
            // An earlier build wrote the game's fifth level as its number.
            if (v == "4" && Values[Values.Count - 1].Value == "ultra") v = "custom";
            // (The game's own settings are the same in both programs; the rest of the table is the layer's.)
            Consoles.Row row = Hustler && !Games ? null : Consoles.Of(Known);
            if (string.IsNullOrEmpty(v) && row != null) v = row.Cells[console];
            return v == "" || v == "-" || v == "?" ? null : v;
        }

        /// The value the option has at default, or null while it is not known. "*" and a value: the layer's.
        string Fallen()
        {
            if (!Own) return Usual;
            if (Default == "*card") return Key == "upscaler" ? (Rtx > 0 ? "dlss" : "fsr") : Engine.Generator(Rtx);
            return Games ? OnConsole(Consoles.Index(Console)) : Default.Substring(1);
        }

        /// The value the option would have with `value` written, on that console.
        public string Stands(string value, string console)
        {
            return value != "default" ? value : Games ? OnConsole(Consoles.Index(console)) : Fallen();
        }

        /// Whose value it is: " (Series S default, PS5 Pro)", or nothing.
        string Owners(string value)
        {
            var of = new List<string>();
            string s = OnConsole(Consoles.S), x = OnConsole(Consoles.X), fallen = Fallen();
            if (s == value && x == value) of.Add(Say.Menu("look.default.sx"));
            else if (s == value) of.Add(Say.Menu("look.default.s"));
            else if (x == value) of.Add(Say.Menu("look.default.x"));
            else if (!Games && value == fallen) of.Add(Say.Menu("look.default.visix"));
            // (Its presets are in its own menu, and feroz's is not one of them.)
            Consoles.Row row = Hustler ? null : Consoles.Of(Key);
            if (row != null)
            {
                string pro = row.Cells[Consoles.Pro];
                if (pro == "=" ? value == (Games ? x : fallen) : pro != "-" && pro == value) of.Add("PS5 Pro");
            }
            return of.Count == 0 ? "" : " (" + string.Join(", ", of.ToArray()) + ")";
        }

        Choice Named(string kept, string value, string text) { return new Choice(kept, text + Owners(value), text); }

        /// The value to show for `value`: what the layer has at default anyway is the default. (Of the game's
        /// own settings a value chosen stays one: the game's differ between the consoles.)
        public string Plain(string value) { return Default.StartsWith("*") && !Main && value == Fallen() ? "default" : value; }

        /// What the main window chooses itself and always writes: it has no "default" here.
        bool Main { get { return Key == "resolution" || Key == "upscaler_mode" || Key == "frame_generation" || Key == "frame_generator"; } }

        string File { get { return Hustler ? (Own ? Native.SettingsIni : Store == "menu" ? Native.MenuIni : Native.ControlsIni) : Own ? Paths.SettingsIni : Store == "menu" ? Paths.MenuIni : Store == "env" ? Paths.EnvFile : Paths.ControlsIni; } }

        public string Usual { get { return !Own ? Default.Substring(1) : Main ? null : "default"; } }

        public string Value
        {
            get { string v = Ini.Get(File, Key); return string.IsNullOrEmpty(v) ? Usual ?? "default" : v; }
            set
            {
                if ((Store == "menu" || Key.StartsWith("LARP_HDR")) && value == Usual) Ini.Remove(File, Key);
                else Ini.Set(File, Own ? Store : null, Key, value);
            }
        }

        /// Whether what goes first (the environment the game is started with) fixes it.
        public bool Fixed(Dictionary<string, string> env)
        {
            return First != "" && (env.ContainsKey(First) || !string.IsNullOrEmpty(Environment.GetEnvironmentVariable(First)));
        }

        public List<Choice> Choices(int rtx) { return Choices(rtx, Value); }

        /// Its values, each once and with whose default it is, while `kept` is chosen: the default stands
        /// in the place of the value it is, unless that very value is chosen; else before the rest.
        public List<Choice> Choices(int rtx, string kept)
        {
            var r = new List<Choice>();
            if (!Own)
            {
                foreach (Choice c in Values)
                {
                    string text = !Hustler && Key == "stream_budget" && c.Value == "" ? Machine.StreamBudget(VramMb) + " MB" : Name(Hustler && c.Text == "menu.value.default" ? "menu.choice.auto" : c.Text);
                    r.Add(Named(c.Value, c.Value, text));
                }
                // Another value the player wrote into visix.env stays.
                if (Store == "env" && !r.Exists(delegate(Choice c) { return c.Value == kept; })) r.Add(new Choice(kept, kept));
                return r;
            }
            string fallen = Main ? null : Fallen(), now = Plain(kept);
            foreach (Choice c in Values)
                if (Offered(c.Value, rtx)) r.Add(Named(c.Value == fallen && c.Value != now ? "default" : c.Value, c.Value, Name(c.Text)));
            if (!Main && !r.Exists(delegate(Choice c) { return c.Value == "default" || c.Value == fallen; }))
                r.Insert(0, fallen == null ? new Choice("default", Say.Menu("look.default.unread")) :
                    Named("default", fallen, Key == "first_person_fov" ? "\u2248" + fallen : fallen == "custom" ? Name("menu.choice.custom") : Name(fallen)));
            return r;
        }

        /// What needs a card or files that are not there is left out.
        bool Offered(string value, int rtx)
        {
            bool ditto = Directory.Exists(Path.Combine(Paths.Bin, "dittosr"));
            if (Key == "upscaler")
                return value == "dlss" ? rtx > 0 : value == "dittosr" ? ditto :
                    value != "xess" || System.IO.File.Exists(Path.Combine(Paths.Bin, "xess", "libxess.dll"));
            if (Key == "frame_generator")
                return value == "dlss" ? rtx >= 40 || Engine.External(rtx) : value == "skodar" ? rtx >= 40 : value != "ditto" || ditto;
            return true;
        }

        public bool Shown(Machine pc)
        {
            if (Hustler)
                switch (Key)
                {
                    case "mfg_unlocker": return pc.RtxSeries >= 20 && pc.RtxSeries <= 40;
                    case "force_mfg_rtx40": return pc.RtxSeries == 40;
                    case "dlss_preset": case "rr_preset": case "rr_raw": return pc.RtxSeries > 0;
                }
            if (Key == "reflex2")
                return System.IO.File.Exists(Path.Combine(Paths.Bin, "reflex2", "sl.latewarp.dll")) ||
                    System.IO.File.Exists(Path.Combine(Paths.Bin, "streamline", "sl.latewarp.dll"));
            if (Key == "reflex" || Key == "nvapi_cvv") return pc.Nvidia;
            return Key != "ray_reconstruction" && Key != "LARP_DLSS_PRESET" || pc.RtxSeries > 0;
        }

        string Name(string text)
        {
            switch (text)
            {
                case "dlss": return "NVIDIA DLSS";
                case "fsr": return "AMD FSR";
                case "xess": return "Intel XeSS";
                case "mvfg": return "MVFG";
                case "skodar": return "Skodar (DLSS)";
                case "ditto": case "dittosr": return "DittoSR";
            }
            return Upper(Say.Menu(text, Hustler) ?? text);
        }

        static string Upper(string t)
        {
            return t.Length == 0 ? t : char.ToUpper(t[0], new System.Globalization.CultureInfo(Say.Code)) + t.Substring(1);
        }
    }

    class OptionTab
    {
        public string Name;
        public List<KeyValuePair<string, List<Option>>> Sections = new List<KeyValuePair<string, List<Option>>>();

        public static Dictionary<string, Option> ByKey()
        {
            var r = new Dictionary<string, Option>();
            foreach (OptionTab t in Read()) foreach (KeyValuePair<string, List<Option>> s in t.Sections) foreach (Option o in s.Value) r[o.Key] = o;
            return r;
        }

        /// The tabs of the F10 menu: settings.txt, which a test of the layer writes from its own list.
        public static List<OptionTab> Read() { return Read(false); }

        /// Visix Hustler's: hustler-settings.txt, which a test of that program writes from its own menu.
        public static List<OptionTab> Read(bool hustler)
        {
            // Made at once in the game, or an action rather than a value; the language is in the main window.
            var left = new List<string> { "language", "panel_shown", "graphics_preset" };
            var tabs = new List<OptionTab>();
            using (var r = new StreamReader(Assembly.GetExecutingAssembly().GetManifestResourceStream(hustler ? "hustler-settings.txt" : "settings.txt"), Encoding.UTF8))
                for (string l; (l = r.ReadLine()) != null; )
                {
                    string[] p = l.Split('\t');
                    if (p[0] == "tab") tabs.Add(new OptionTab { Name = p[1] });
                    else if (p[0] == "section") tabs[tabs.Count - 1].Sections.Add(new KeyValuePair<string, List<Option>>(p[1], new List<Option>()));
                    else if (p.Length == 8 && !left.Contains(p[1]))
                    {
                        var o = new Option { Store = p[0], Key = p[1], Label = p[2], About = p[3], Default = p[4], First = p[6], Hustler = hustler };
                        foreach (string v in p[7].Split('|')) { int at = v.IndexOf('='); o.Values.Add(new Choice(v.Substring(0, at), v.Substring(at + 1))); }
                        // Two sections of one name in a tab are shown as one.
                        List<KeyValuePair<string, List<Option>>> s = tabs[tabs.Count - 1].Sections;
                        string name = s[s.Count - 1].Key;
                        s.Find(delegate(KeyValuePair<string, List<Option>> x) { return x.Key == name; }).Value.Add(o);
                    }
                }
            if (hustler) return Filled(tabs);
            // DLSS's model is no option of the menu: a line of visix.env, read when the game starts.
            foreach (OptionTab t in tabs)
                foreach (KeyValuePair<string, List<Option>> s in t.Sections)
                {
                    int at = s.Value.FindIndex(delegate(Option x) { return x.Key == "upscaler_mode"; });
                    if (at < 0) continue;
                    var model = new Option { Store = "env", Key = "LARP_DLSS_PRESET", Label = "dlss.model", About = "dlss.model.about", Default = "=M", First = "" };
                    foreach (string v in new[] { "M", "K", "L" }) model.Values.Add(new Choice(v, v));
                    s.Value.Insert(at + 1, model);
                }
            // So is HDR; without its lines it is off, or the program's own value.
            var hdr = new Option { Store = "env", Key = "LARP_HDR", Label = "hdr", About = "hdr.about", Default = "=0", First = "" };
            hdr.Values.Add(new Choice("0", "menu.choice.off")); hdr.Values.Add(new Choice("1", "menu.choice.on"));
            var white = new Option { Store = "env", Key = "LARP_HDR_PAPER_WHITE", Label = "hdr.white", About = "hdr.white.about", Default = "=150", First = "" };
            foreach (string v in new[] { "80", "100", "120", "150", "200", "250", "300", "400", "500" }) white.Values.Add(new Choice(v, v + " nits"));
            var most = new Option { Store = "env", Key = "LARP_HDR_MAX_NITS", Label = "hdr.max", About = "hdr.max.about", Default = "=", First = "" };
            most.Values.Add(new Choice("", "hdr.max.screen"));
            foreach (string v in new[] { "400", "500", "600", "800", "1000", "1500", "2000", "4000" }) most.Values.Add(new Choice(v, v + " nits"));
            foreach (OptionTab t in tabs)
                foreach (KeyValuePair<string, List<Option>> s in t.Sections)
                    if (s.Value.Exists(delegate(Option x) { return x.Key == "display_mode"; })) s.Value.AddRange(new[] { hdr, white, most });
            return Filled(tabs);
        }

        /// Without what has nothing in it.
        static List<OptionTab> Filled(List<OptionTab> tabs)
        {
            foreach (OptionTab t in tabs) t.Sections.RemoveAll(delegate(KeyValuePair<string, List<Option>> s) { return s.Value.Count == 0; });
            tabs.RemoveAll(delegate(OptionTab t) { return t.Sections.Count == 0; });
            return tabs;
        }
    }

    /// Starting the layer.
    /// Mods the player has put in themselves: both programs load every .dll and .asi of these folders before the
    /// game starts. One that is off has ".off" after its name, which neither of them reads.
    static class Mods
    {
        const string Off = ".off";

        public class Item
        {
            public string Path;
            public bool On { get { return !Path.EndsWith(Off, StringComparison.OrdinalIgnoreCase); } }
            public string Name { get { string n = System.IO.Path.GetFileName(Path); return On ? n : n.Substring(0, n.Length - Off.Length); } }
        }

        /// The one the window opens: of both programs.
        public static string Folder { get { return Path.Combine(Paths.Root, "mods"); } }

        /// Every folder the program chosen reads (the layer's `mods.rs`, Visix Hustler's `dirs_of`).
        public static string[] Folders()
        {
            string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            return Native.Chosen
                ? new[] { Folder, Path.Combine(Native.Root, "mods"), Path.Combine(local, "darner", "mods"), Path.Combine(Native.Root, "native", "mods") }
                : new[] { Folder, Path.Combine(Paths.Bin, "mods"), Path.Combine(local, "larp", "mods") };
        }

        static bool IsMod(string name)
        {
            if (name.EndsWith(Off, StringComparison.OrdinalIgnoreCase)) name = name.Substring(0, name.Length - Off.Length);
            return name.EndsWith(".dll", StringComparison.OrdinalIgnoreCase) || name.EndsWith(".asi", StringComparison.OrdinalIgnoreCase);
        }

        public static List<Item> All() { return In(Folders()); }

        public static List<Item> In(string[] folders)
        {
            var all = new List<Item>();
            foreach (string d in folders)
            {
                string[] files;
                try { files = Directory.GetFiles(d); } catch (Exception) { continue; }
                Array.Sort(files, StringComparer.OrdinalIgnoreCase);
                foreach (string f in files) if (IsMod(Path.GetFileName(f))) all.Add(new Item { Path = f });
            }
            return all;
        }

        public static void Set(Item i, bool on)
        {
            if (i.On == on) return;
            string to = on ? i.Path.Substring(0, i.Path.Length - Off.Length) : i.Path + Off;
            File.Move(i.Path, to);
            i.Path = to;
        }

        /// Whether the game starts with them at all.
        public static bool Wanted
        {
            get { return Ini.Get(Paths.LauncherIni, "mods") != "off"; }
            set { Ini.Set(Paths.LauncherIni, "visix", "mods", value ? "on" : "off"); }
        }

        /// How many the next start loads.
        public static int Count() { return Wanted ? All().FindAll(delegate(Item i) { return i.On; }).Count : 0; }
    }

    static class Engine
    {
        public static readonly string[] ControlKeys = { "auto", "mnk", "xbox", "ps" };

        /// What makes the frames between the game's: Skodar (DLSS) on RTX 40 and 50,
        /// AMD FSR's, which any card runs, on the rest.
        public static string Generator(int rtx) { return rtx >= 40 ? "skodar" : External(rtx) ? "dlss" : "fsr"; }

        public static string MfgFolder { get { return Path.Combine(Paths.Bin, "mfg"); } }

        /// RTX 20 and 30: whether a DLL the player put in bin\mfg opens DLSS's frames there.
        public static bool External(int rtx)
        {
            return (rtx == 20 || rtx == 30) && (MfgUnlocker.Installed || Xemfg.Installed);
        }

        /// RTX 40: Streamline makes one frame to each there, 3x and more take an unlocker's DLL.
        /// `maker`: the frame_generator of the settings; the card's own is Skodar.
        public static bool NeedsXemfg(int rtx, string maker)
        {
            return rtx == 40 && !Xemfg.Installed && !MfgUnlocker.Installed && (maker == null || maker == "" || maker == "default" || maker == "skodar");
        }

        public static Dictionary<string, string> Env(string gameDir, string controls, int rtx)
        {
            var e = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            if (File.Exists(Paths.EnvFile))
                foreach (string raw in File.ReadAllLines(Paths.EnvFile, Encoding.UTF8))
                {
                    string l = raw.Trim();
                    int at = l.IndexOf('=');
                    if (l.Length == 0 || l[0] == '#' || at <= 0) continue;
                    e[l.Substring(0, at).Trim()] = l.Substring(at + 1).Trim();
                }
            // RTX 40: the layer's own MFG unlocker, for 3x and 4x. It changes two bytes of
            // NVIDIA's DLSS-G in memory, never the file. RTX 50 has them without it.
            // With Intel XeSS none of it: one generator at a time, and its swap chain is not Streamline's.
            bool xess = Xess.Chosen;
            if (xess && !e.ContainsKey("LARP_XESS_FG")) e["LARP_XESS_FG"] = "2";
            if (!xess && (rtx == 40 || External(rtx)) && !e.ContainsKey("LARP_MFG_UNLOCKER")) e["LARP_MFG_UNLOCKER"] = "1";
            // XeMFG on any card, and then alone: a DLL named so is the only one the layer loads.
            if (!xess && Xemfg.Installed && !e.ContainsKey("LARP_MFG_UNLOCKER_DLL")) e["LARP_MFG_UNLOCKER_DLL"] = Xemfg.Dll;
            if (Sm86.Used(rtx) && !e.ContainsKey("LARP_SM86_DLL")) e["LARP_SM86_DLL"] = Sm86.Dll;
            if (!Mods.Wanted) e["LARP_NO_MODS"] = "1";
            if (!e.ContainsKey("LARP_SCREENSHOT_DIR")) e["LARP_SCREENSHOT_DIR"] = Paths.Shots;
            e["LARP_GAME_DIR"] = gameDir;
            e["LARP_CACHE_DIR"] = Paths.Cache;
            e["LARP_DATA_DIR"] = Paths.Data;
            e["LARP_DLSS_PATH"] = Path.Combine(Paths.Bin, "dlss");
            e["LARP_FSR_PATH"] = Path.Combine(Paths.Bin, "fsr");
            e["LARP_SHADER_REPLACE"] = Path.Combine(Paths.Bin, "shader-replace");
            e["LARP_CONTROLS_INI"] = Path.Combine(Paths.Root, "controls.ini");
            switch (controls)
            {
                case "mnk":
                    e["LARP_MOUSE_CAMERA"] = "direct";
                    e["LARP_KEYBOARD_DRIVING"] = "1"; e["LARP_VEHICLE_AUTO_CENTER"] = "0";
                    break;
                case "xbox":
                case "ps":
                    e["LARP_KEYBOARD_DRIVING"] = "0";
                    break;
            }
            return e;
        }

        /// Whether the game menu's own file says what `controls` stands for.
        static bool Says(string controls, string menu)
        {
            string c = Ini.Get(menu, "controls"), p = Ini.Get(menu, "prompts");
            switch (controls)
            {
                case "mnk": return c == "mnk";
                case "xbox": return c == "pad" && p != "playstation";
                case "ps": return c == "pad" && p == "playstation";
            }
            return string.IsNullOrEmpty(c) || c == "auto";
        }

        /// The controls as the game menu's file has them: a change made with F10 is one here.
        public static string MenuControls(string controls) { return MenuControls(controls, Paths.MenuIni); }

        /// The same of the menu's file of either program: both have the same names and values.
        public static string MenuControls(string controls, string menu)
        {
            foreach (string k in new[] { controls, "auto", "mnk", "ps", "xbox" }) if (k != null && Says(k, menu)) return k;
            return "auto";
        }

        /// The console and the controls go to the game menu's file, not to the command line or the
        /// environment, which would keep the F10 menu from changing them.
        public static void ToMenu(string console, string controls) { ToMenu(console, controls, Paths.MenuIni); }

        public static void ToMenu(string console, string controls, string menu)
        {
            if (Ini.Get(menu, "console") != console) Ini.Set(menu, null, "console", console);
            if (Says(controls, menu)) return;
            if (controls == "auto") { Ini.Remove(menu, "controls"); Ini.Remove(menu, "prompts"); return; }
            Ini.Set(menu, null, "controls", controls == "mnk" ? "mnk" : "pad");
            Ini.Set(menu, null, "prompts", controls == "mnk" ? "keys" : controls == "ps" ? "playstation" : "xbox");
            if (controls == "ps") Ini.Set(menu, null, "ds_triggers", "1");
        }

        /// Through cmd, so that the output goes straight to the log file and
        /// closing this window cannot disturb the game. The paths go in as
        /// variables: cmd does not read signs inside their values again.
        public static ProcessStartInfo Command(string gameDir, string controls, int budget, int rtx, string log)
        {
            var p = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "cmd.exe"));
            p.Arguments = "/d /v:off /s /c \"\"%VISIX_ENGINE%\" run \"%VISIX_GAME%\"" +
                (Ini.Get(Paths.MenuIni, "stream_budget") == null ? " --stream-budget " + budget : "") + " --execute > \"%VISIX_LOG%\" 2>&1\"";
            p.UseShellExecute = false;
            p.CreateNoWindow = true;
            p.WorkingDirectory = Paths.Root;
            foreach (KeyValuePair<string, string> kv in Env(gameDir, controls, rtx))
                p.EnvironmentVariables[kv.Key] = kv.Value;
            p.EnvironmentVariables["VISIX_ENGINE"] = Paths.Engine;
            p.EnvironmentVariables["VISIX_GAME"] = Path.Combine(gameDir, Paths.GameExe);
            p.EnvironmentVariables["VISIX_LOG"] = log;
            return p;
        }

        public static bool Running()
        {
            foreach (Process p in Process.GetProcessesByName("larp"))
                try { if (string.Equals(p.MainModule.FileName, Paths.Engine, StringComparison.OrdinalIgnoreCase)) return true; }
                catch (Exception) { }
            return false;
        }
    }

    /// Visix Hustler (VisixNative before), the package's second program: it turns the game into a Windows program with a PC
    /// renderer of its own. It has its own settings, saves and shader cache, all in its folder; only the
    /// game's folder (read), NVIDIA's and AMD's files are shared. What it draws with, native\render.pack,
    /// is made here from the player's own copy of the game and is never in the package.
    static class Native
    {
        public static string Root { get { return Path.Combine(Paths.Root, "VisixHustler"); } }
        public static string Program { get { return Path.Combine(Root, "darner.exe"); } }
        public static string Game { get { return Path.Combine(Root, "native", "darner.exe"); } }
        public static string Pack { get { return Path.Combine(Root, "native", "render.pack"); } }
        public static string Data { get { return Path.Combine(Root, "data"); } }
        public static string Cache { get { return Path.Combine(Root, "cache-next"); } }
        public static string Logs { get { return Path.Combine(Root, "logs"); } }
        public static string Folder { get { return Path.Combine(Data, Paths.TitleId); } }
        public static string MenuIni { get { return Path.Combine(Folder, "menu_style.ini"); } }
        /// The pack, room to make it in, and the pipelines the driver compiles.
        public const int NeedGb = 12;
        public const string Name = "Visix Hustler";
        public static string SettingsIni { get { return Path.Combine(Folder, "settings.ini"); } }
        /// The program reads one beside itself first.
        public static string ControlsIni
        {
            get
            {
                foreach (string dir in new[] { Path.GetDirectoryName(Game), Root })
                    if (File.Exists(Path.Combine(dir, "controls.ini"))) return Path.Combine(dir, "controls.ini");
                return Path.Combine(Folder, "controls.ini");
            }
        }

        /// What it is started with, but for the game's folder.
        public static Dictionary<string, string> Env(int rtx = 0)
        {
            var p = new ProcessStartInfo { UseShellExecute = false };
            Env(p, "", rtx);
            var r = new Dictionary<string, string>();
            foreach (System.Collections.DictionaryEntry e in p.EnvironmentVariables) if ((string)e.Value != "") r[((string)e.Key).ToUpperInvariant()] = (string)e.Value;
            return r;
        }

        /// Which of the two the window is for. Kept; Visix until the player chooses.
        public static bool Chosen
        {
            get { return Installed && Ini.Get(Paths.LauncherIni, "program") == "hustler"; }
            set { Ini.Set(Paths.LauncherIni, "visix", "program", value ? "hustler" : "visix"); }
        }

        public static bool Installed { get { return File.Exists(Program); } }
        /// Everything was made once. (A new driver or card is seen to by the program itself, in a window of its own.)
        public static bool Ready { get { return File.Exists(Pack) && File.Exists(Path.Combine(Root, "native", "prepared.txt")); } }

        /// On a fresh install without a pipeline list yet, `darner native-ready` finishes stage 1 (`render.pack`),
        /// compiles what needs no list, prints `steps done`, and exits 0 without writing `prepared.txt`. Creating an
        /// empty `prepared.txt` lets the launcher start the game while keeping darner's own `is_done()` false so the
        /// full pipeline list is compiled after the first play session.
        public static bool FinishPrepare(int code, bool stepsDone)
        {
            if (code != 0) return false;
            if (Ready) return true;
            if (!stepsDone || !File.Exists(Pack)) return false;
            string marker = Path.Combine(Root, "native", "prepared.txt");
            Directory.CreateDirectory(Path.GetDirectoryName(marker));
            File.WriteAllText(marker, "");
            return Ready;
        }

        /// Whether its game is open. The same file also compiles behind a closed game, without a window.
        public static bool Running()
        {
            foreach (Process p in Process.GetProcessesByName("darner"))
                try { if (string.Equals(p.MainModule.FileName, Game, StringComparison.OrdinalIgnoreCase) && p.MainWindowHandle != IntPtr.Zero) return true; }
                catch (Exception) { }
            return false;
        }

        public static void Env(ProcessStartInfo p, string gameDir, int rtx = 0)
        {
            p.EnvironmentVariables["DARNER_HOME"] = Root;
            p.EnvironmentVariables["DARNER_DATA_DIR"] = Data;
            p.EnvironmentVariables["DARNER_CACHE_DIR"] = Cache;
            p.EnvironmentVariables["DARNER_GAME_DIR"] = gameDir;
            p.EnvironmentVariables["DARNER_UPDATE_CHECK"] = "0";
            if (!Mods.Wanted) p.EnvironmentVariables["DARNER_NO_MODS"] = "1";
            // Weather & rain fixes: on by default in every preset unless the player picked otherwise.
            string weather = Ini.Get(SettingsIni, "weather");
            if (!p.EnvironmentVariables.ContainsKey("DARNER_WEATHER_FIX") && weather != "varied")
                p.EnvironmentVariables["DARNER_WEATHER_FIX"] = "1";
            if (!p.EnvironmentVariables.ContainsKey("DARNER_RAIN_FIX") && weather != "game")
                p.EnvironmentVariables["DARNER_RAIN_FIX"] = "1";
            // Frame generation unlockers and SM86 accelerator.
            bool xess = UsesXess(Ini.Get(SettingsIni, "frame_generation"));
            if (!xess && Xemfg.Installed)
            {
                Xemfg.SyncForHustler();
                if (!p.EnvironmentVariables.ContainsKey("DARNER_MFG_UNLOCKER")) p.EnvironmentVariables["DARNER_MFG_UNLOCKER"] = "1";
                if (!p.EnvironmentVariables.ContainsKey("DARNER_MFG_UNLOCKER_DLL")) p.EnvironmentVariables["DARNER_MFG_UNLOCKER_DLL"] = Xemfg.Dll;
            }
            else if (!xess && rtx == 40)
            {
                if (!p.EnvironmentVariables.ContainsKey("DARNER_MFG_UNLOCKER")) p.EnvironmentVariables["DARNER_MFG_UNLOCKER"] = "1";
            }
            else if (!xess && (rtx == 20 || rtx == 30) && MfgUnlocker.Installed)
            {
                if (!p.EnvironmentVariables.ContainsKey("DARNER_MFG_UNLOCKER")) p.EnvironmentVariables["DARNER_MFG_UNLOCKER"] = "1";
                if (!p.EnvironmentVariables.ContainsKey("DARNER_MFG_UNLOCKER_DLL"))
                    p.EnvironmentVariables["DARNER_MFG_UNLOCKER_DLL"] = Path.Combine(Engine.MfgFolder, MfgUnlocker.Dll);
            }
            if (Sm86.Used(rtx) && !p.EnvironmentVariables.ContainsKey("DARNER_SM86_DLL"))
                p.EnvironmentVariables["DARNER_SM86_DLL"] = Sm86.Dll;
            foreach (string[] v in new[] { new[] { "DARNER_DLSS_PATH", "dlss" }, new[] { "DARNER_STREAMLINE_DIR", "streamline" }, new[] { "DARNER_FSR_PATH", "fsr" } })
                if (Directory.Exists(Path.Combine(Paths.Bin, v[1]))) p.EnvironmentVariables[v[0]] = Path.Combine(Paths.Bin, v[1]);
            if (Xess.Installed) p.EnvironmentVariables["DARNER_XESS_PATH"] = Path.Combine(Paths.Bin, "xess");
        }

        /// Makes everything before a first start, and says how far it is line by line.
        public static ProcessStartInfo Prepare(string gameDir)
        {
            var p = new ProcessStartInfo(Program, "native-ready \"" + Path.Combine(gameDir, Paths.GameExe) + "\"");
            p.UseShellExecute = false; p.CreateNoWindow = true; p.WorkingDirectory = Root;
            p.RedirectStandardOutput = true; p.StandardOutputEncoding = Encoding.UTF8;
            Env(p, gameDir);
            return p;
        }

        public static ProcessStartInfo Command(string gameDir, string log, int rtx = 0)
        {
            var p = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "cmd.exe"));
            p.Arguments = "/d /v:off /s /c \"\"%VISIX_ENGINE%\" run \"%VISIX_GAME%\" --execute > \"%VISIX_LOG%\" 2>&1\"";
            p.UseShellExecute = false; p.CreateNoWindow = true; p.WorkingDirectory = Root;
            Env(p, gameDir, rtx);
            p.EnvironmentVariables["VISIX_ENGINE"] = Program;
            p.EnvironmentVariables["VISIX_GAME"] = Path.Combine(gameDir, Paths.GameExe);
            p.EnvironmentVariables["VISIX_LOG"] = log;
            return p;
        }

        /// "step 1 1 native.step.programs 40 200": which work, and how much of it in percent. Null: another line.
        public static string Step(string line, out int percent)
        {
            percent = 0;
            string[] w = line.Split(' ');
            long done, all;
            if (w.Length < 6 || w[0] != "step" || !long.TryParse(w[4], out done) || !long.TryParse(w[5], out all)) return null;
            if (all > 0) percent = (int)Math.Max(0, Math.Min(100, done * 100 / all));
            return w[3] == "native.step.programs" ? "native.pack" : "native.pipes";
        }

        /// What this window has of its settings, in its own files. They have Visix's names and values, but for DLSS as
        /// the maker of frames, which is "skodar" there. All else is changed in its own menu.
        public static void Keep(string console, string controls, string resolution, string quality, string frames, string language, int rtx)
        {
            Directory.CreateDirectory(Folder);
            // From here only once: the language is a row of its menu too.
            if (Ini.Get(MenuIni, "language") == null) Ini.Set(MenuIni, null, "language", language);
            Engine.ToMenu(console, controls, MenuIni);
            Set("resolution", resolution);
            Set("upscaler_mode", quality);
            if (Unset("upscaler")) Set("upscaler", rtx > 0 ? "dlss" : "fsr");
            if (frames == Xess.Value)
            {
                Set("frame_generation", "2x");
                Set("frame_generator", Xess.Value);
            }
            else
            {
                Set("frame_generation", frames);
                string curGen = Ini.Get(SettingsIni, "frame_generator");
                bool follow = rtx < 40 && Engine.External(rtx) && curGen == "fsr";
                if (Unset("frame_generator") || curGen == Xess.Value || follow)
                    Set("frame_generator", Generator(rtx));
            }
            // As Visix has them by default (its sharpening is 0.2 by itself). Once: the player's own afterwards.
            if (Ini.Get(Paths.LauncherIni, "hustler_defaults") == null)
            {
                if (Unset("heat_haze")) Set("heat_haze", "off");
                if (Unset("weather")) Set("weather", "rain");
                Ini.Set(Paths.LauncherIni, "visix", "hustler_defaults", "set");
            }
        }

        public static string Generator(int rtx) { return rtx >= 40 || Engine.External(rtx) ? "dlss" : "fsr"; }

        /// Whether Hustler's own settings have Intel XeSS making frames right now.
        public static bool UsesXess(string generation)
        {
            return Ini.Get(SettingsIni, "frame_generator") == Xess.Value && !string.IsNullOrEmpty(generation) && generation != "off" && generation != "default";
        }

        static bool Unset(string key) { string v = Ini.Get(SettingsIni, key); return string.IsNullOrEmpty(v) || v == "default"; }

        static void Set(string key, string value)
        {
            if (value != null && Ini.Get(SettingsIni, key) != value) Ini.Set(SettingsIni, "picture", key, value);
        }

        static void SetUntested(string key, string value)
        {
            if (value != null && Ini.Get(SettingsIni, key) != value) Ini.Set(SettingsIni, "untested", key, value);
        }

        public static readonly string[] PicturePresets = { "custom", "ultra", "low", "medium", "high", "veryhigh", "max" };
        public static readonly string[] ConsolePresets = { "custom", "series-x", "series-s", "ps5-pro" };

        public static string PicturePresetName(string preset)
        {
            return Say.Menu("look.start.picture_preset." + preset, true) ?? preset;
        }

        public static string ConsolePresetName(string preset)
        {
            if (preset == "series-x") return "Xbox Series X";
            if (preset == "series-s") return "Xbox Series S";
            if (preset == "ps5-pro") return "PS5 Pro (by feroz)";
            return Say.Menu("look.preset.custom");
        }

        static bool PicturePresetValues(string preset, out string console, out string resolution, out string upscalerMode, out string textureDetail, out string rayTracing, out bool setLight)
        {
            console = resolution = upscalerMode = textureDetail = rayTracing = null; setLight = false;
            switch (preset)
            {
                case "ultra":
                    console = "series-s"; resolution = "1920x1080"; upscalerMode = "performance"; textureDetail = "2 levels down"; rayTracing = "off"; return true;
                case "low":
                    console = "series-s"; resolution = "1920x1080"; upscalerMode = "performance"; textureDetail = "1 level down"; rayTracing = "off"; setLight = true; return true;
                case "medium":
                    console = "series-s"; resolution = "1920x1080"; upscalerMode = "quality"; textureDetail = "1 level down"; rayTracing = "off"; setLight = true; return true;
                case "high":
                    console = "series-x"; resolution = "2560x1440"; upscalerMode = "quality"; textureDetail = "1 level down"; rayTracing = "off"; setLight = true; return true;
                case "veryhigh":
                    console = "series-x"; resolution = "2560x1440"; upscalerMode = "native"; textureDetail = "default"; rayTracing = "software"; setLight = true; return true;
                case "max":
                    console = "series-x"; resolution = "3840x2160"; upscalerMode = "native"; textureDetail = "default"; rayTracing = "hardware"; setLight = true; return true;
            }
            return false;
        }

        /// Applies one of Hustler's F10 picture presets to its own INI files.
        public static void ApplyPicturePreset(string preset)
        {
            Directory.CreateDirectory(Folder);
            Ini.Set(MenuIni, null, "picture_preset", preset);
            string console, resolution, mode, detail, rt; bool light;
            if (!PicturePresetValues(preset, out console, out resolution, out mode, out detail, out rt, out light)) return;
            Ini.Set(MenuIni, null, "console", console);
            Set("resolution", resolution);
            Set("upscaler_mode", mode);
            Set("texture_detail", detail);
            Ini.Set(MenuIni, null, "ray_tracing", rt);
            if (light)
            {
                Ini.Set(MenuIni, null, "light_estimate", "0.8");
                Ini.Set(MenuIni, null, "reflection_estimate", "1");
                Ini.Set(MenuIni, null, "fog_cap", "1");
            }
        }

        public static string ActivePicturePreset()
        {
            string kept = Ini.Get(MenuIni, "picture_preset");
            string console, resolution, mode, detail, rt; bool light;
            if (string.IsNullOrEmpty(kept) || !PicturePresetValues(kept, out console, out resolution, out mode, out detail, out rt, out light))
                return "custom";
            string curDetail = Ini.Get(SettingsIni, "texture_detail") ?? "default";
            string curRt = Ini.Get(MenuIni, "ray_tracing") ?? "hardware";
            if (Ini.Get(MenuIni, "console") == console && Ini.Get(SettingsIni, "resolution") == resolution
                && Ini.Get(SettingsIni, "upscaler_mode") == mode && curDetail == detail && curRt == rt)
                return kept;
            return "custom";
        }

        /// Applies a console-look preset (Series X, Series S, or PS5 Pro) in Hustler with heat haze off,
        /// sharpening 0.2, 1:1 texture scaling, and rain fix on.
        public static void ApplyConsolePreset(string consolePreset)
        {
            if (consolePreset != "series-x" && consolePreset != "series-s" && consolePreset != "ps5-pro") return;
            Directory.CreateDirectory(Folder);
            bool pro = consolePreset == "ps5-pro";
            Ini.Set(MenuIni, null, "console", pro ? "series-x" : consolePreset);
            Ini.Set(MenuIni, null, "picture_preset", "custom");
            Ini.Set(MenuIni, null, "ray_tracing", "hardware");
            Ini.Set(MenuIni, null, "light_estimate", "0.8");
            Ini.Set(MenuIni, null, "reflection_estimate", "1");
            Ini.Set(MenuIni, null, "fog_cap", "1");
            Ini.Set(MenuIni, null, "aniso", pro ? "16" : "default");
            Set("texture_detail", "default");
            Set("heat_haze", "off");
            Set("upscaler_sharpening", "0.2");
            Set("scaling_mode", "1/1");
            Set("weather", "rain");
            // PS5 Pro (by feroz) settings supported by Hustler; reset to default for Series X/S.
            Set("reflex", pro ? "boost" : "default");
            Set("ray_reconstruction", pro ? "on" : "default");
            Set("rr_raw", pro ? "on" : "default");
            Set("frame_rate", pro ? "60" : "default");
            Set("motion_blur", pro ? "off" : "default");
            Set("motion_blur_limit", pro ? "4" : "default");
            Set("motion_blur_scale", pro ? "0.25" : "default");
            SetUntested("desired_fps", pro ? "60" : "default");
            SetUntested("global_illumination_quality", pro ? "high" : "default");
            SetUntested("bvh_quality", pro ? "ultra" : "default");
            SetUntested("rt_lod_light_shadows", pro ? "on" : "default");
            SetUntested("shadow_alpha_shadow_quality", pro ? "high" : "default");
            SetUntested("shadow_soft_shadows", pro ? "low" : "default");
        }

        public static string ActiveConsolePreset()
        {
            string c = Ini.Get(MenuIni, "console");
            if (c != "series-x" && c != "series-s") return "custom";
            string rt = Ini.Get(MenuIni, "ray_tracing");
            bool rtOk = string.IsNullOrEmpty(rt) || rt == "default" || rt == "hardware";
            if (!rtOk || !Unset("texture_detail") || Ini.Get(SettingsIni, "heat_haze") != "off"
                || Ini.Get(SettingsIni, "upscaler_sharpening") != "0.2" || Ini.Get(SettingsIni, "scaling_mode") != "1/1")
                return "custom";
            bool pro = c == "series-x"
                && Ini.Get(SettingsIni, "ray_reconstruction") == "on"
                && Ini.Get(SettingsIni, "rr_raw") == "on"
                && Ini.Get(SettingsIni, "frame_rate") == "60"
                && Ini.Get(SettingsIni, "global_illumination_quality") == "high"
                && Ini.Get(SettingsIni, "bvh_quality") == "ultra"
                && Ini.Get(SettingsIni, "shadow_soft_shadows") == "low";
            if (pro) return "ps5-pro";
            bool hasProOverrides = Ini.Get(SettingsIni, "global_illumination_quality") == "high"
                || Ini.Get(SettingsIni, "bvh_quality") == "ultra"
                || Ini.Get(SettingsIni, "shadow_soft_shadows") == "low";
            return hasProOverrides ? "custom" : c;
        }

        public static DateTime Last(string logs)
        {
            DateTime last = DateTime.MinValue;
            try { foreach (string f in Directory.GetFiles(logs, "*.log")) { DateTime t = File.GetLastWriteTime(f); if (t > last) last = t; } }
            catch (Exception) { }
            return last;
        }
    }

    class Choice
    {
        /// Short: without whose default it is, where that has no room.
        public string Value, Text, Short;
        public Choice(string value, string text) { Value = value; Text = Short = text; }
        public Choice(string value, string text, string brief) { Value = value; Text = text; Short = brief; }
        public override string ToString() { return Text; }
    }

    class Step : Panel
    {
        public Label Head = new Label(), Body = new Label();
        public Button Action = new Button();
        Color light = Theme.Wait;
        public Step(string head, string button, float s)
        {
            BackColor = Theme.Card;
            Head.Text = head; Head.Font = Theme.Bold; Head.ForeColor = Theme.Text; Head.AutoSize = true;
            Head.Location = new Point((int)(40 * s), (int)(8 * s));
            Body.ForeColor = Theme.Dim; Body.AutoEllipsis = true;
            Body.Location = new Point((int)(40 * s), (int)(30 * s));
            Theme.Flat(Action, false);
            Action.Text = button;
            Controls.Add(Head); Controls.Add(Body); Controls.Add(Action);
            Resize += delegate {
                Action.Size = new Size((int)(120 * s), (int)(32 * s));
                Action.Location = new Point(Width - Action.Width - (int)(14 * s), (Height - Action.Height) / 2);
                Control leftMost = Action;
                if (Second != null && showSecond)
                {
                    Second.Bounds = new Rectangle(leftMost.Left - (int)((Wide + 6) * s), Action.Top, (int)(Wide * s), Action.Height);
                    leftMost = Second;
                }
                if (Third != null && showThird)
                {
                    Third.Bounds = new Rectangle(leftMost.Left - (int)((Wide3 + 6) * s), Action.Top, (int)(Wide3 * s), Action.Height);
                    leftMost = Third;
                }
                Body.Size = new Size(leftMost.Left - Body.Left - (int)(10 * s), Height - Body.Top - (int)(4 * s));
            };
            Paint += delegate(object o, PaintEventArgs e) {
                e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
                using (var b = new SolidBrush(light)) e.Graphics.FillEllipse(b, 16 * s, 12 * s, 11 * s, 11 * s);
            };
        }
        /// Smaller buttons left of the first.
        public Button Second, Third;
        public int Wide = 96, Wide3 = 96;
        bool showSecond = true, showThird = true;
        public void Add(string text)
        {
            Second = new Button { Text = text };
            Theme.Flat(Second, false);
            Controls.Add(Second);
            LayoutButtons();
        }
        public void AddThird(string text)
        {
            Third = new Button { Text = text };
            Theme.Flat(Third, false);
            Controls.Add(Third);
            LayoutButtons();
        }
        public void ShowButtons(bool second, bool third)
        {
            showSecond = second; showThird = third;
            if (Second != null) Second.Visible = second;
            if (Third != null) Third.Visible = third;
            LayoutButtons();
        }
        public void LayoutButtons() { OnResize(EventArgs.Empty); }
        public void Show(Color c, string body) { light = c; Body.Text = body; Invalidate(); }
    }

    static class Theme
    {
        public static readonly Color Back = Color.FromArgb(10, 74, 86), Card = Color.FromArgb(7, 50, 60),
            Text = Color.FromArgb(236, 238, 245), Dim = Color.FromArgb(172, 205, 212), Accent = Color.FromArgb(18, 140, 162),
            Good = Color.FromArgb(70, 200, 130), Warn = Color.FromArgb(240, 180, 60), Bad = Color.FromArgb(235, 90, 90),
            Wait = Color.FromArgb(84, 128, 138);
        public static Font Normal = new Font("Segoe UI", 9f), Bold = new Font("Segoe UI Semibold", 10f),
            Big = new Font("Segoe UI Semibold", 22f), Play = new Font("Segoe UI Semibold", 14f);
        public static void Flat(Button b, bool accent)
        {
            b.FlatStyle = FlatStyle.Flat; b.FlatAppearance.BorderSize = 0; b.ForeColor = Text; b.Cursor = Cursors.Hand;
            b.BackColor = accent ? Accent : Color.FromArgb(18, 106, 122);
            b.UseVisualStyleBackColor = false;
        }
        public static void List(ComboBox c, int height)
        {
            c.DropDownStyle = ComboBoxStyle.DropDownList; c.FlatStyle = FlatStyle.Flat;
            c.BackColor = Card; c.ForeColor = Text;
            c.DrawMode = DrawMode.OwnerDrawFixed; c.ItemHeight = height;
            c.DrawItem += delegate(object o, DrawItemEventArgs e) {
                bool hot = (e.State & DrawItemState.Selected) != 0 && (e.State & DrawItemState.ComboBoxEdit) == 0;
                using (var b = new SolidBrush(hot ? Accent : Card)) e.Graphics.FillRectangle(b, e.Bounds);
                string text = e.Index >= 0 ? c.Items[e.Index].ToString() : "";
                var item = e.Index >= 0 ? c.Items[e.Index] as Choice : null;
                if (item != null && (e.State & DrawItemState.ComboBoxEdit) != 0 && TextRenderer.MeasureText(text, c.Font).Width > e.Bounds.Width) text = item.Short;
                if (e.Index >= 0)
                    TextRenderer.DrawText(e.Graphics, text, c.Font, e.Bounds, c.Enabled ? Text : Wait,
                        TextFormatFlags.VerticalCenter | TextFormatFlags.Left | TextFormatFlags.EndEllipsis);
            };
            // The open list as wide as its longest line.
            c.DropDown += delegate {
                int w = c.Width;
                foreach (object i in c.Items) w = Math.Max(w, TextRenderer.MeasureText(i.ToString(), c.Font).Width + (c.Items.Count > c.MaxDropDownItems ? SystemInformation.VerticalScrollBarWidth : 0) + 8);
                c.DropDownWidth = w;
            };
        }
    }

    class MainForm : Form
    {
        readonly Machine pc = Machine.Read();
        readonly float s;
        readonly Step game, system, nvidia, save;
        readonly ToolTip tips = new ToolTip();
        readonly ComboBox console = new ComboBox(), controls = new ComboBox(), resolution = new ComboBox(),
            quality = new ComboBox(), frames = new ComboBox(), language = new ComboBox(), preset = new ComboBox(),
            hustlerPreset = new ComboBox(), hustlerConsolePreset = new ComboBox();
        readonly Dictionary<string, Option> options = OptionTab.ByKey();
        readonly Button play = new Button(), photos = new Button(), first = new Button(), second = new Button(), unlocker = new Button(), xemfg = new Button(), update = new Button(), details = new Button(), mods = new Button();
        readonly Label framesName, title, note, hustler;
        Label presetName, hustlerPresetName, hustlerConsolePresetName;
        readonly Label status = new Label();
        readonly ProgressBar bar = new ProgressBar();
        string gameDir = "";
        bool busy, running, wasOpen;
        /// The work that makes Visix Hustler's files, while it runs.
        Process making;
        bool stopped;

        int S(float v) { return (int)(v * s); }

        static Bitmap Logo(int size)
        {
            var b = new Bitmap(size, size);
            using (Stream png = Assembly.GetExecutingAssembly().GetManifestResourceStream("logo.png"))
            using (Image full = Image.FromStream(png))
            using (Graphics g = Graphics.FromImage(b))
            {
                g.InterpolationMode = System.Drawing.Drawing2D.InterpolationMode.HighQualityBicubic;
                g.PixelOffsetMode = System.Drawing.Drawing2D.PixelOffsetMode.HighQuality;
                g.DrawImage(full, 0, 0, size, size);
            }
            return b;
        }

        public MainForm()
        {
            using (Graphics g = CreateGraphics()) s = g.DpiX / 96f;
            Text = "Visix";
            Icon = Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location);
            AutoScaleMode = AutoScaleMode.None;
            FormBorderStyle = FormBorderStyle.FixedSingle; MaximizeBox = false;
            StartPosition = FormStartPosition.CenterScreen;
            BackColor = Theme.Back; ForeColor = Theme.Text; Font = Theme.Normal;
            ClientSize = new Size(S(680), S(644));

            title = new Label { Text = "VISIX", Font = Theme.Big, ForeColor = Theme.Text, AutoSize = true, Location = new Point(S(108), S(12)) };
            var sub = new Label { Text = Say.S("sub"), ForeColor = Theme.Dim, AutoSize = true, Location = new Point(S(112), S(56)) };
            Controls.Add(title); Controls.Add(sub);
            AddChoice("", language, 454, 6, Array.ConvertAll(Say.Codes, delegate(string c) { return new Choice(c, Say.Texts(c)["name"]); }));
            Pick(language, Say.Code, "en");
            language.SelectionChangeCommitted += delegate { Language(); };
            Theme.Flat(update, true); update.Visible = false;
            update.SetBounds(S(454), S(56), S(206), S(26));
            update.Click += delegate { Open(Updates.Page); };
            Controls.Add(update);
            ShowUpdate();
            Shown += delegate {
                if (!Updates.First()) return;
                var t = new Thread(delegate() { Updates.Look(); if (Updates.Newer != null) Ui(TellUpdate); });
                t.IsBackground = true;
                t.Start();
            };
            Controls.Add(new PictureBox { Image = Logo(S(78)), Bounds = new Rectangle(S(20), S(5), S(78), S(78)) });

            game = AddStep(Say.S("step.game"), Say.S("pick"), 86);
            system = AddStep(Say.S("step.pc"), Say.S("heap"), 145);
            nvidia = AddStep(Say.S("step.nv"), Say.S("get"), 204);
            save = AddStep(Say.S("step.save"), Say.S("save.open"), 263);
            save.Add(Say.S("save.load"));
            system.Add(Say.S("cache"));
            system.Second.Click += delegate { CacheButton(); };
            if (pc.RtxSeries >= 20)
            {
                nvidia.Wide = 122; nvidia.Add("");
                nvidia.Second.Click += delegate { Sm86Button(); };
                nvidia.Wide3 = 104; nvidia.AddThird("");
                nvidia.Third.Click += delegate { Dlss5Button(); };
            }
            save.Action.Click += delegate { OpenSaves(); };
            save.Second.Click += delegate { LoadSaves(); };
            game.Action.Click += delegate { PickGame(); };
            system.Action.Click += delegate { ShaderHeap(); };
            nvidia.Action.Click += delegate { Download(); };

            presetName = AddChoice(Say.Menu("look.preset.label"), preset, 20, 323, Array.ConvertAll(Consoles.Presets, delegate(string p) { return new Choice(p, Consoles.Name(p)); }));
            var said = note = new Label { Text = Say.S("preset.note"), ForeColor = Theme.Dim, AutoEllipsis = true };
            bool older = pc.RtxSeries == 20 || pc.RtxSeries == 30;
            said.SetBounds(S(237), S(323), S(older ? 206 : 423), S(48));
            tips.SetToolTip(said, said.Text);
            Controls.Add(said);
            preset.SelectionChangeCommitted += delegate { Preset(); };
            AddChoice(Say.S("mode"), console, 20, 377, new[] { new Choice("series-x", Say.S("mode.x")), new Choice("series-s", Say.S("mode.s")) });
            AddChoice(Say.S("pads"), controls, 237, 377, new[] { new Choice("auto", Say.S("pads.auto")), new Choice("mnk", Say.S("pads.mnk")),
                new Choice("xbox", Say.S("pads.xbox")), new Choice("ps", Say.S("pads.ps")) });
            AddChoice(Say.S("res"), resolution, 454, 377, new[] { new Choice("1280x720", "1280 x 720"), new Choice("1920x1080", "1920 x 1080"),
                new Choice("1920x1200", "1920 x 1200"), new Choice("2560x1440", "2560 x 1440"), new Choice("2560x1600", "2560 x 1600"),
                new Choice("3440x1440", "3440 x 1440"), new Choice("3840x2160", "3840 x 2160"), new Choice("5120x2160", "5120 x 2160"),
                new Choice("5160x2160", "5160 x 2160") });
            AddChoice(Say.S("quality"), quality, 20, 431, new[] { new Choice("native", Say.S("q.native")), new Choice("ultra quality", Say.S("q.ultra")),
                new Choice("quality", Say.S("q.quality")), new Choice("balanced", Say.S("q.balanced")), new Choice("performance", Say.S("q.performance")),
                new Choice("ultra performance", Say.S("q.ultraperf")) });
            framesName = AddChoice("", frames, 237, 431, new Choice[0]);

            Theme.Flat(details, false); details.Text = Say.S("details");
            details.SetBounds(S(454), S(455), S(206), S(27));
            details.Click += delegate { Details(); };
            Controls.Add(details);
            Theme.Flat(unlocker, false);
            unlocker.SetBounds(S(454), S(343), S(206), S(26));
            unlocker.Visible = older;
            unlocker.Click += delegate { Unlocker(); };
            Controls.Add(unlocker);
            Theme.Flat(xemfg, false);
            xemfg.SetBounds(S(454), S(426), S(206), S(26));
            xemfg.Click += delegate { XemfgButton(); };
            Controls.Add(xemfg);

            Theme.Flat(play, true); play.Font = Theme.Play; play.Text = Say.S("play");
            play.SetBounds(S(20), S(494), S(352), S(50));
            Theme.Flat(photos, false); photos.Text = Say.S("photos");
            photos.SetBounds(S(380), S(494), S(136), S(50));
            photos.Click += delegate { using (var f = new PhotosForm(s)) f.ShowDialog(this); };
            Controls.Add(photos);
            Theme.Flat(mods, false);
            mods.SetBounds(S(524), S(494), S(136), S(50));
            mods.Click += delegate { ModsButton(); };
            Controls.Add(mods);
            play.Click += delegate { if (Native.Chosen) NativeButton(); else Play(); };
            play.Paint += delegate(object o, PaintEventArgs e) {
                if (play.Enabled) return;
                using (var b = new SolidBrush(Theme.Card)) e.Graphics.FillRectangle(b, play.ClientRectangle);
                TextRenderer.DrawText(e.Graphics, play.Text, play.Font, play.ClientRectangle, Theme.Wait, TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter);
            };
            Controls.Add(play);
            hustlerPresetName = AddChoice(Say.Menu("look.start.picture_preset.label", true), hustlerPreset, 20, 323,
                Array.ConvertAll(Native.PicturePresets, delegate(string p) { return new Choice(p, Native.PicturePresetName(p)); }));
            hustlerConsolePresetName = AddChoice(Say.S("native.console.preset"), hustlerConsolePreset, 237, 323,
                Array.ConvertAll(Native.ConsolePresets, delegate(string p) { return new Choice(p, Native.ConsolePresetName(p)); }));
            hustlerPreset.SelectionChangeCommitted += delegate { HustlerPicturePreset(); };
            hustlerConsolePreset.SelectionChangeCommitted += delegate { HustlerConsolePreset(); };
            hustler = new Label { Text = Say.S("native.tip") + "\n" + Say.S("native.more"), ForeColor = Theme.Dim, AutoEllipsis = true, Visible = false };
            hustler.SetBounds(S(454), S(323), S(206), S(50));
            tips.SetToolTip(hustler, hustler.Text);
            Controls.Add(hustler);
            bar.SetBounds(S(20), S(550), S(640), S(6)); bar.Visible = false; Controls.Add(bar);
            status.ForeColor = Theme.Dim; status.SetBounds(S(20), S(560), S(640), S(40)); Controls.Add(status);

            AddLink(Say.S("link.logs"), delegate { ZipLogs(); });
            AddLink(Say.S("link.shortcut"), delegate { Shortcut(); });
            AddLink(Say.S("link.folder"), delegate { Open(Paths.Root); });
            AddLink(Say.S("link.help"), delegate { Open(Path.Combine(Paths.Root, Say.S("readme"))); });
            // The version, read from the program's own version info, small in the bottom left corner.
            Version own = Assembly.GetExecutingAssembly().GetName().Version;
            Controls.Add(new Label { Text = "v" + own.ToString(3), ForeColor = Theme.Wait, Font = new Font("Segoe UI", 7.5f),
                TextAlign = ContentAlignment.MiddleLeft, Bounds = new Rectangle(S(8), S(628), S(200), S(15)) });
            // The maker's mark, small in the bottom right corner.
            Controls.Add(new Label { Text = "made by six#0189 on Fluxer", ForeColor = Theme.Wait, Font = new Font("Segoe UI", 7.5f),
                TextAlign = ContentAlignment.MiddleRight, Bounds = new Rectangle(S(400), S(628), S(272), S(15)) });

            if (Native.Installed)
            {
                // Two programs: which one, over everything that is about it.
                foreach (Control c in Controls) if (c.Top >= S(80)) c.Top += S(36);
                ClientSize = new Size(S(680), S(680));
                Tab(first, "Visix Classic", 20, false);
                Tab(second, Native.Name, 344, true);
                tips.SetToolTip(second, Say.S("native.tip"));
            }
            ShowProgram();
            LoadChoices();
            // Kept at once, so that this window and the game's menu never disagree.
            foreach (ComboBox c in new[] { console, controls, resolution, quality }) c.SelectionChangeCommitted += delegate { Keep(); };
            frames.SelectionChangeCommitted += delegate { FramesPicked(); };
            Accept(this);
            string saved = File.Exists(Paths.GameDirFile) ? File.ReadAllText(Paths.GameDirFile).Trim().Trim('"') : "";
            if (saved != "" && File.Exists(Path.Combine(saved, Paths.GameExe))) gameDir = saved;
            Refresh3();
            var timer = new System.Windows.Forms.Timer { Interval = 2000 };
            timer.Tick += delegate {
                if (busy || running) return;
                bool open = GameOpen();
                // A game this window did not start has ended: its F10 changes are read too.
                if (wasOpen && !open) { LoadChoices(); Refresh3(); } else SetPlay();
                wasOpen = open;
            };
            timer.Start();
            Activated += delegate { ShowMods(); };
            Disposed += delegate { timer.Dispose(); };
            FormClosing += delegate(object o, FormClosingEventArgs e) {
                if (!busy) return;
                e.Cancel = MessageBox.Show(this, Say.S(making != null ? "native.closing" : "closing"), "Visix", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes;
                if (!e.Cancel) StopMaking();
            };
        }

        void Tab(Button b, string name, int x, bool own)
        {
            Theme.Flat(b, false); b.Font = Theme.Bold; b.Text = name;
            b.SetBounds(S(x), S(86), S(316), S(30));
            b.Click += delegate {
                if (busy || running || GameOpen() || Native.Chosen == own) return;
                try { SaveChoices(); Native.Chosen = own; }
                catch (Exception e) { status.Text = Say.S("write.failed") + " " + e.Message; return; }
                status.Text = "";
                ShowProgram(); LoadChoices(); Refresh3();
            };
            Controls.Add(b);
        }

        /// What is there for the program chosen, and what only the other one has.
        void ShowProgram()
        {
            bool own = Native.Chosen;
            title.Text = own ? "VISIX HUSTLER" : "VISIX";
            first.BackColor = own ? Theme.Card : Theme.Accent; second.BackColor = own ? Theme.Accent : Theme.Card;
            first.ForeColor = own ? Theme.Dim : Theme.Text; second.ForeColor = own ? Theme.Text : Theme.Dim;
            foreach (Control c in new Control[] { preset, presetName, note, system.Action }) c.Visible = !own;
            system.ShowButtons(!own, false);
            xemfg.Visible = true;
            unlocker.Visible = pc.RtxSeries == 20 || pc.RtxSeries == 30;
            nvidia.ShowButtons(pc.RtxSeries >= 20, own && pc.RtxSeries >= 20);
            foreach (Control c in new Control[] { hustlerPreset, hustlerPresetName, hustlerConsolePreset, hustlerConsolePresetName }) c.Visible = own;
            hustler.Visible = own && !(pc.RtxSeries == 20 || pc.RtxSeries == 30);
            ShowMods();
        }

        void ShowMods()
        {
            int n = Mods.Count();
            mods.Text = n > 0 ? Say.S("mods.count", n) : Say.S("mods");
        }

        void ModsButton()
        {
            if (busy || running || GameOpen()) { status.Text = Say.S("game.first"); return; }
            using (var f = new ModsForm(s)) f.ShowDialog(this);
            ShowMods();
        }

        static bool GameOpen() { return Engine.Running() || Native.Installed && Native.Running(); }

        /// Saves dropped anywhere on the window.
        void Accept(Control c)
        {
            c.AllowDrop = true;
            c.DragEnter += delegate(object o, DragEventArgs e) {
                e.Effect = !busy && !running && e.Data.GetDataPresent(DataFormats.FileDrop) ? DragDropEffects.Copy : DragDropEffects.None;
            };
            c.DragDrop += delegate(object o, DragEventArgs e) {
                var files = e.Data.GetData(DataFormats.FileDrop) as string[];
                // Not in the drop itself: the window it came from waits for its end.
                if (files != null && files.Length > 0) Ui(delegate { Activate(); BringIn(files[0]); });
            };
            foreach (Control i in c.Controls) Accept(i);
        }

        void OpenSaves()
        {
            try { Directory.CreateDirectory(Saves.Folder); } catch (Exception e) { status.Text = e.Message; return; }
            Open(Saves.Folder);
        }

        void LoadSaves()
        {
            if (busy || running || GameOpen()) { status.Text = Say.S("game.first"); return; }
            Saves.Found known = null;
            Work(false, delegate { known = Saves.Known(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData)); }, delegate {
                if (known != null)
                {
                    DialogResult r = MessageBox.Show(this, Say.S("save.found", known.Where, Told(known)), Say.S("save.load"), MessageBoxButtons.YesNoCancel, MessageBoxIcon.Question);
                    if (r == DialogResult.Cancel) return;
                    if (r == DialogResult.Yes) { Install(known); return; }
                }
                using (var d = new FolderBrowserDialog { Description = Say.S("save.pick"), ShowNewFolderButton = false })
                    if (d.ShowDialog(this) == DialogResult.OK) BringIn(d.SelectedPath);
            });
        }

        void BringIn(string item)
        {
            if (busy || running || GameOpen()) { status.Text = Say.S("game.first"); return; }
            if (Dlss5.IsNamed(item))
            {
                try { Dlss5.Install(item); SetPlay(); status.Text = Say.S("dlss5.ready"); }
                catch (Exception e) { MessageBox.Show(this, e.Message, "DLSS 5", MessageBoxButtons.OK, MessageBoxIcon.Warning); }
                return;
            }
            Saves.Found found = null;
            Work(false, delegate { found = Saves.Find(item); }, delegate {
                if (found == null) { MessageBox.Show(this, Say.S("save.none", item), Say.S("save.load"), MessageBoxButtons.OK, MessageBoxIcon.Warning); return; }
                if (Saves.Same(found)) { status.Text = Say.S("save.same"); return; }
                if (MessageBox.Show(this, Say.S("save.ask", found.Where, Told(found)), Say.S("save.load"), MessageBoxButtons.YesNo, MessageBoxIcon.Question) == DialogResult.Yes) Install(found);
            });
        }

        static string Told(Saves.Found f) { return Say.S("save.count", f.Slots, f.Last.ToString("g")); }

        void Install(Saves.Found found)
        {
            if (GameOpen()) { status.Text = Say.S("game.first"); return; }
            string backup = null;
            Work(false, delegate { backup = Saves.Install(found); }, delegate {
                status.Text = Say.S("save.done") + (backup == null ? "" : " " + Say.S("save.kept", backup));
            });
        }

        void ShowUpdate()
        {
            update.Visible = Updates.Newer != null;
            // (Not by Visible, which stays false until the window is up.)
            if (Updates.Newer != null) update.Text = Say.S("update", Updates.Newer);
        }

        /// Not over a download or the game: the button alone then, and the window the next time.
        void TellUpdate()
        {
            ShowUpdate();
            if (Updates.Told || busy || running || GameOpen() || !CanFocus) return;
            try { Updates.Told = true; } catch (Exception) { }
            if (MessageBox.Show(this, Say.S("update.ask", Updates.Newer), "Visix", MessageBoxButtons.YesNo, MessageBoxIcon.Information) == DialogResult.Yes) Open(Updates.Page);
        }

        /// Set when the window closes to come back in another language.
        public bool Again;

        void Language()
        {
            string code = Picked(language);
            if (code == null || code == Say.Code) return;
            if (busy || running || GameOpen()) { Pick(language, Say.Code, "en"); status.Text = Say.S("game.first"); return; }
            try
            {
                SaveChoices();
                Ini.Set(Paths.LauncherIni, "visix", "language", code);
                // The menu in the game follows; it can be changed there on its own.
                SetGame("language", code);
                if (Native.Installed && File.Exists(Native.MenuIni)) Ini.Set(Native.MenuIni, null, "language", code);
            }
            catch (Exception e)
            {
                MessageBox.Show(this, Say.S("write.failed") + "\n\n" + e.Message, "Visix", MessageBoxButtons.OK, MessageBoxIcon.Error);
                Pick(language, Say.Code, "en");
                return;
            }
            Say.Code = code;
            Again = true;
            Close();
        }

        Step AddStep(string head, string button, int y)
        {
            var p = new Step(head, button, s);
            p.SetBounds(S(20), S(y), S(640), S(54));
            Controls.Add(p);
            return p;
        }

        Label AddChoice(string name, ComboBox c, int x, int y, Choice[] items)
        {
            var label = new Label { Text = name, ForeColor = Theme.Dim, AutoSize = true, Location = new Point(S(x), S(y)) };
            Controls.Add(label);
            Theme.List(c, S(20));
            c.SetBounds(S(x), S(y + 20), S(206), S(26));
            foreach (Choice i in items) c.Items.Add(i);
            Controls.Add(c);
            return label;
        }

        int linkAt;
        void AddLink(string text, EventHandler click)
        {
            if (linkAt == 0) linkAt = S(20);
            var l = new LinkLabel { Text = text, AutoSize = true, Location = new Point(linkAt, S(612)), LinkColor = Theme.Dim, ActiveLinkColor = Theme.Text, LinkBehavior = LinkBehavior.HoverUnderline };
            l.LinkClicked += delegate(object o, LinkLabelLinkClickedEventArgs e) { click(o, e); };
            Controls.Add(l);
            linkAt += l.PreferredWidth + S(24);
        }

        public static string Picked(ComboBox c) { var i = c.SelectedItem as Choice; return i == null ? null : i.Value; }

        public static void Pick(ComboBox c, string value, string otherwise)
        {
            string want = string.IsNullOrEmpty(value) || value == "default" ? otherwise : value;
            foreach (Choice i in c.Items) if (i.Value == want) { c.SelectedItem = i; return; }
            // A value set in the game's own menu that this list has not: kept as it is.
            var own = new Choice(want, want);
            c.Items.Add(own);
            c.SelectedItem = own;
        }

        string ScreenSize()
        {
            Rectangle b = Screen.PrimaryScreen.Bounds;
            return ScreenSizeFor(b.Width, b.Height);
        }

        public static string ScreenSizeFor(int w, int h)
        {
            if (w == 5160 && h == 2160) return "5160x2160";
            if (w == 5120 && h == 2160) return "5120x2160";
            if (w == 1920 && h == 1200) return "1920x1200";
            if (w == 2560 && h == 1600) return "2560x1600";
            return h < 1080 ? "1280x720" : "1920x1080";
        }

        void LoadChoices()
        {
            if (Native.Chosen) { LoadHustler(); return; }
            // Once this launcher has written the game menu's file, that has the word: F10 changes it.
            string c = Ini.Get(Paths.LauncherIni, "controls"), menu = Ini.Get(Paths.MenuIni, "console");
            bool kept = Ini.Get(Paths.LauncherIni, "menu") == "set";
            Pick(console, kept && (menu == "series-s" || menu == "series-x") ? menu : Ini.Get(Paths.LauncherIni, "console"), Advice.Console(pc));
            Pick(controls, kept || string.IsNullOrEmpty(c) || c == "auto" ? Engine.MenuControls(c) : c, "auto");
            LoadGameChoices();
        }

        /// Its own files have the word; where they say nothing yet, it begins with what Visix has.
        void LoadHustler()
        {
            string menu = Ini.Get(Native.MenuIni, "console");
            Pick(console, menu == "series-s" || menu == "series-x" ? menu : Ini.Get(Paths.LauncherIni, "console"), Advice.Console(pc));
            Pick(controls, File.Exists(Native.MenuIni) ? Engine.MenuControls(null, Native.MenuIni) : Ini.Get(Paths.LauncherIni, "controls"), "auto");
            Pick(resolution, Ini.Get(Native.SettingsIni, "resolution") ?? Ini.Get(Paths.SettingsIni, "resolution"), ScreenSize());
            Pick(quality, Ini.Get(Native.SettingsIni, "upscaler_mode") ?? Ini.Get(Paths.SettingsIni, "upscaler_mode"), "quality");
            LoadFrames(Ini.Get(Native.SettingsIni, "frame_generation"));
            ShowHustlerPresets();
        }

        void ShowHustlerPresets()
        {
            Pick(hustlerPreset, Native.ActivePicturePreset(), "custom");
            Pick(hustlerConsolePreset, Native.ActiveConsolePreset(), "custom");
        }

        void HustlerPicturePreset()
        {
            string to = Picked(hustlerPreset);
            if (busy || running || GameOpen()) { ShowHustlerPresets(); status.Text = Say.S("game.first"); return; }
            try
            {
                SaveChoices();
                Native.ApplyPicturePreset(to);
                LoadHustler();
                if (to != "custom") status.Text = Say.Menu("look.preset.set").Replace("{}", Native.PicturePresetName(to));
            }
            catch (Exception e)
            {
                MessageBox.Show(this, Say.S("write.failed") + "\n\n" + e.Message, "Visix", MessageBoxButtons.OK, MessageBoxIcon.Error);
                LoadHustler();
            }
        }

        void HustlerConsolePreset()
        {
            string to = Picked(hustlerConsolePreset);
            if (busy || running || GameOpen()) { ShowHustlerPresets(); status.Text = Say.S("game.first"); return; }
            if (to == "custom") return;
            try
            {
                SaveChoices();
                Native.ApplyConsolePreset(to);
                LoadHustler();
                status.Text = Say.S("native.console.set", Native.ConsolePresetName(to));
            }
            catch (Exception e)
            {
                MessageBox.Show(this, Say.S("write.failed") + "\n\n" + e.Message, "Visix", MessageBoxButtons.OK, MessageBoxIcon.Error);
                LoadHustler();
            }
        }

        void Keep()
        {
            try { SaveChoices(); if (Native.Chosen) ShowHustlerPresets(); else ShowPreset(); }
            catch (Exception e) { status.Text = Say.S("write.failed") + " " + e.Message; }
        }

        void LoadGameChoices()
        {
            Pick(resolution, Ini.Get(Paths.SettingsIni, "resolution"), ScreenSize());
            Pick(quality, Ini.Get(Paths.SettingsIni, "upscaler_mode"), "quality");
            LoadFrames(Ini.Get(Paths.SettingsIni, "frame_generation"));
            ShowPreset();
        }

        static string Kept(Option o) { return o.Value; }

        string ActivePreset()
        {
            Option.Console = Picked(console); Option.Rtx = pc.RtxSeries; Option.VramMb = pc.VramMb;
            Dictionary<string, string> env = Engine.Env("", Picked(controls), pc.RtxSeries);
            return Consoles.Active(options, Picked(console), Kept, delegate(Option o) { return o.Fixed(env); });
        }

        /// The preset the options are, and its note: the PS5 Pro one's says what to do about flicker.
        void ShowPreset()
        {
            string now = ActivePreset();
            Pick(preset, now, "custom");
            bool pro = now == "ps5-pro";
            note.Text = pro ? Say.Menu("look.preset.soft") : Say.S("preset.note");
            note.ForeColor = pro ? Theme.Warn : Theme.Dim;
            tips.SetToolTip(note, pro ? note.Text + "\n\n" + Say.S("preset.note") : note.Text);
        }

        /// Every option as the console chosen has it, or as the player had them.
        void Preset()
        {
            string to = Picked(preset);
            if (busy || running || GameOpen()) { ShowPreset(); status.Text = Say.S("game.first"); return; }
            try
            {
                SaveChoices();
                string now = ActivePreset();
                if (to == now) return;
                List<KeyValuePair<string, string>> values = Consoles.Values(to, null);
                if (values == null) { ShowPreset(); status.Text = Say.Menu("look.preset.none"); return; }
                if (now == "custom") Consoles.PutAside(Consoles.OwnText(options, Picked(console), Kept));
                Dictionary<string, string> env = Engine.Env("", Picked(controls), pc.RtxSeries);
                Option o;
                foreach (KeyValuePair<string, string> v in values)
                    if (v.Key == "console") Ini.Set(Paths.MenuIni, null, "console", v.Value);
                    else if (options.TryGetValue(v.Key, out o) && !o.Fixed(env) && o.Value != v.Value) o.Value = v.Value == "default" && o.Usual != null ? o.Usual : v.Value;
                Xess.Chosen = false;
                LoadChoices();
                status.Text = Say.Menu("look.preset.set").Replace("{}", Consoles.Name(to));
            }
            catch (Exception e)
            {
                MessageBox.Show(this, Say.S("write.failed") + "\n\n" + e.Message, "Visix", MessageBoxButtons.OK, MessageBoxIcon.Error);
                LoadChoices();
            }
        }

        void LoadFrames(string value)
        {
            bool own = Native.Chosen;
            string maker = Ini.Get(own ? Native.SettingsIni : Paths.SettingsIni, "frame_generator");
            bool external = Engine.External(pc.RtxSeries), card = pc.RtxSeries >= 40 || external,
                dlss = maker == "mvfg" || card && (maker != "fsr" || external);
            framesName.Text = Say.S("frames", maker == "mvfg" ? "MVFG" : dlss ? "DLSS" : "AMD FSR");
            unlocker.Text = MfgUnlocker.Installed ? Say.S("mfg.off") : Say.S("mfg.on");
            xemfg.Text = Xemfg.Installed ? Say.S("xe.off") : Say.S("xe.on");
            frames.Items.Clear();
            string[] choices = !dlss ? new[] { "off", "2x" }
                : own && (pc.RtxSeries >= 50 || Xemfg.Installed) ? new[] { "off", "2x", "3x", "4x", "5x", "6x" }
                : new[] { "off", "2x", "3x", "4x" };
            foreach (string v in choices)
                frames.Items.Add(new Choice(v, v == "off" ? Say.S("off") : v != "2x" && !own && Engine.NeedsXemfg(pc.RtxSeries, maker) ? v + " (XeMFG)" : v));
            // FSR makes one frame to each, whatever was chosen before.
            if (!dlss && !string.IsNullOrEmpty(value) && value != "off" && value != "default") value = "2x";
            frames.Items.Add(new Choice(Xess.Value, "2x (Intel XeSS)"));
            if (own ? Native.UsesXess(value) : Xess.Chosen) { value = Xess.Value; framesName.Text = Say.S("frames", "Intel XeSS"); }
            Pick(frames, value, "off");
        }

        /// The frames list. Intel's files are asked for first; until they are there the choice stays as it was.
        void FramesPicked()
        {
            string v = Picked(frames);
            if (v == Xess.Value && !Xess.Installed)
            {
                LoadFrames(Ini.Get(Native.Chosen ? Native.SettingsIni : Paths.SettingsIni, "frame_generation"));
                if (busy || MessageBox.Show(this, Say.S("xs.ask", Xess.DownloadMb(), Xess.Page), "Intel XeSS", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
                Work(true, delegate {
                    Xess.Fetch(delegate(string what, int pct) {
                        Ui(delegate { if (busy) { bar.Value = Math.Min(100, pct); status.Text = Say.S("loading", what, pct); } });
                    });
                }, delegate {
                    if (!Xess.Installed) { status.Text = Say.S("mfg.gone"); return; }
                    Pick(frames, Xess.Value, "off");
                    FramesPicked();
                });
                return;
            }
            Keep();
            LoadFrames(v);
            if (v == Xess.Value) status.Text = Say.S("xs.ready");
            else if (!Native.Chosen && (v == "3x" || v == "4x") && Engine.NeedsXemfg(pc.RtxSeries, Ini.Get(Paths.SettingsIni, "frame_generator"))) status.Text = Say.S("xe.needed");
        }

        void Unlocker()
        {
            if (busy || running || GameOpen()) { status.Text = Say.S("game.first"); return; }
            if (!MfgUnlocker.Installed && Sm86.Installed) { MessageBox.Show(this, Say.S("sm86.other"), "3x/4x", MessageBoxButtons.OK, MessageBoxIcon.Information); return; }
            if (MfgUnlocker.Installed)
            {
                if (MessageBox.Show(this, Say.S("mfg.remove"),
                    "3x/4x", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
                try { MfgUnlocker.Remove(); status.Text = Say.S("mfg.removed"); }
                catch (Exception e) { status.Text = Say.S("mfg.notremoved", e.Message); }
                LoadFrames(Picked(frames));
                Keep();
                return;
            }
            string ask = Say.S("mfg.ask", MfgUnlocker.Page);
            if (MessageBox.Show(this, ask, "3x/4x", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            Work(true, delegate {
                MfgUnlocker.Fetch(delegate(string what, int pct) {
                    Ui(delegate { if (busy) { bar.Value = Math.Min(100, pct); status.Text = Say.S("loading", what, pct); } });
                });
            }, delegate {
                LoadFrames(Picked(frames));
                Keep();
                status.Text = MfgUnlocker.Installed ? Say.S("mfg.ready")
                    : Say.S("mfg.gone");
            });
        }

        void XemfgButton()
        {
            if (busy || running || GameOpen()) { status.Text = Say.S("game.first"); return; }
            if (!Xemfg.Installed && Sm86.Installed) { MessageBox.Show(this, Say.S("sm86.other"), "XeMFG", MessageBoxButtons.OK, MessageBoxIcon.Information); return; }
            if (Xemfg.Installed)
            {
                if (MessageBox.Show(this, Say.S("xe.remove"), "XeMFG", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
                try { Xemfg.Remove(); status.Text = Say.S("xe.removed"); }
                catch (Exception e) { status.Text = Say.S("mfg.notremoved", e.Message); }
                LoadFrames(Picked(frames));
                Keep();
                return;
            }
            // It is NVIDIA's DLSS-G that shows its frames: without those files the game does not load it at all.
            if (Nvidia.Missing().Count > 0) { Download(Say.S("xe.first") + "\n\n", XemfgButton); return; }
            string ask;
            try { ask = Say.S("xe.ask", Xemfg.Page, Xemfg.DownloadMb()); }
            catch (Exception e) { status.Text = e.Message; return; }
            if (MessageBox.Show(this, ask, "XeMFG", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            Work(true, delegate {
                Xemfg.Fetch(pc.RtxSeries, delegate(string what, int pct) {
                    Ui(delegate { if (busy) { bar.Value = Math.Min(100, pct); status.Text = Say.S("loading", what, pct); } });
                });
            }, delegate {
                LoadFrames(Picked(frames));
                Keep();
                status.Text = Say.S(Xemfg.Said());
            });
        }

        void Sm86Button()
        {
            if (busy || running || GameOpen()) { status.Text = Say.S("game.first"); return; }
            if (Sm86.Installed)
            {
                if (MessageBox.Show(this, Say.S("sm86.remove"), "DLSS", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
                try { Sm86.Remove(); status.Text = Say.S("sm86.removed"); }
                catch (Exception e) { status.Text = Say.S("mfg.notremoved", e.Message); }
                SetPlay();
                return;
            }
            string no = MfgUnlocker.Installed || Xemfg.Installed ? Say.S("sm86.other") : pc.Driver > 0 && pc.Driver < Sm86.LeastDriver ? Say.S("sm86.driver", (pc.Driver / 100) + "." + (pc.Driver % 100).ToString("00")) : null;
            if (no != null) { MessageBox.Show(this, no, "DLSS", MessageBoxButtons.OK, MessageBoxIcon.Information); return; }
            if (MessageBox.Show(this, Say.S("sm86.ask", Sm86.Page, (Sm86.Zip.Size + 999999) / 1000000), "DLSS", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            Work(true, delegate {
                Sm86.Fetch(delegate(string what, int pct) {
                    Ui(delegate { if (busy) { bar.Value = Math.Min(100, pct); status.Text = Say.S("loading", what, pct); } });
                });
            }, delegate { status.Text = Sm86.Installed ? Say.S("sm86.ready") : Say.S("mfg.gone"); });
        }

        void Dlss5Button()
        {
            if (busy || running || GameOpen()) { status.Text = Say.S("game.first"); return; }
            if (Dlss5.Installed)
            {
                if (MessageBox.Show(this, Say.S("dlss5.remove"), "DLSS 5", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
                try { Dlss5.Remove(); status.Text = Say.S("dlss5.removed"); }
                catch (Exception e) { status.Text = Say.S("mfg.notremoved", e.Message); }
                SetPlay();
                return;
            }
            using (var d = new OpenFileDialog { Title = Say.S("dlss5.pick"), Filter = "nvngx_dlssnr.dll|nvngx_dlssnr.dll|DLL (*.dll)|*.dll", CheckFileExists = true })
            {
                if (d.ShowDialog(this) != DialogResult.OK) return;
                try { Dlss5.Install(d.FileName); SetPlay(); status.Text = Say.S("dlss5.ready"); }
                catch (Exception e) { MessageBox.Show(this, e.Message, "DLSS 5", MessageBoxButtons.OK, MessageBoxIcon.Warning); }
            }
        }

        void CacheButton()
        {
            if (busy || running || GameOpen()) { status.Text = Say.S("game.first"); return; }
            string from = Paths.Cache, to;
            using (var f = new CacheForm(s))
            {
                if (f.ShowDialog(this) != DialogResult.OK) return;
                to = f.Chosen;
            }
            if (string.Equals(from, to, StringComparison.OrdinalIgnoreCase)) return;
            string no = CacheFolder.Problem(from, to);
            if (no != null) { MessageBox.Show(this, no, Say.S("cache"), MessageBoxButtons.OK, MessageBoxIcon.Warning); return; }
            try
            {
                if (CacheFolder.Holds(to))
                {
                    if (MessageBox.Show(this, Say.S("cache.there", to, from), Say.S("cache"), MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
                    CacheFolder.Use(to);
                }
                else
                {
                    DialogResult r = !CacheFolder.Holds(from) ? DialogResult.No : MessageBox.Show(this, Say.S("cache.move", from, to), Say.S("cache"), MessageBoxButtons.YesNoCancel, MessageBoxIcon.Question);
                    if (r == DialogResult.Cancel) return;
                    if (r == DialogResult.Yes) { CopyCache(from, to); return; }
                    CacheFolder.Use(to);
                }
                Refresh3();
                status.Text = Say.S("cache.done", to);
            }
            catch (Exception e) { MessageBox.Show(this, Say.S("write.failed") + "\n\n" + e.Message, Say.S("cache"), MessageBoxButtons.OK, MessageBoxIcon.Error); }
        }

        void CopyCache(string from, string to)
        {
            Dictionary<string, long> copied = null;
            string what = Say.S("cache");
            status.Text = what;
            Work(true, delegate {
                copied = CacheFolder.Copy(from, to, delegate(int pct) {
                    Ui(delegate { if (busy) { bar.Value = Math.Min(100, pct); status.Text = Say.S("loading", what, pct); } });
                });
            }, delegate {
                status.Text = Say.S("cache.done", to);
                if (MessageBox.Show(this, Say.S("cache.old", to, from), what, MessageBoxButtons.YesNo, MessageBoxIcon.Question, MessageBoxDefaultButton.Button2) != DialogResult.Yes) return;
                Work(false, delegate { CacheFolder.Drop(from, copied); }, delegate { status.Text = Say.S("cache.done", to); });
            });
        }

        void Details()
        {
            if (busy || running || GameOpen()) { status.Text = Say.S("game.first"); return; }
            try
            {
                SaveChoices();
                Option.Console = Picked(console); Option.Rtx = pc.RtxSeries; Option.VramMb = pc.VramMb;
                using (var f = new DetailForm(pc, Picked(controls), ScreenSize(), s))
                    if (f.ShowDialog(this) == DialogResult.OK) { XessGivesWay(); LoadChoices(); status.Text = Say.S("details.saved"); }
            }
            catch (Exception e)
            {
                MessageBox.Show(this, Say.S("write.failed") + "\n\n" + e.Message, "Visix", MessageBoxButtons.OK, MessageBoxIcon.Error);
            }
        }

        /// Frames chosen in the detailed settings are DLSS's or FSR's: Intel's go off then.
        static void XessGivesWay()
        {
            string v = Ini.Get(Paths.SettingsIni, "frame_generation");
            if (!Native.Chosen && v != null && v != "off" && v != "default") Xess.Chosen = false;
        }

        void SaveChoices()
        {
            if (Native.Chosen)
            {
                Native.Keep(Picked(console), Picked(controls), Picked(resolution), Picked(quality), Picked(frames), Say.Code, pc.RtxSeries);
                return;
            }
            // Full screen from the first start; afterwards as chosen (the layer's own default is a window).
            if (Ini.Get(Paths.LauncherIni, "screen") == null)
            {
                if (Ini.Get(Paths.MenuIni, "display_mode") == null) Ini.Set(Paths.MenuIni, null, "display_mode", "borderless");
                Ini.Set(Paths.LauncherIni, "visix", "screen", "set");
            }
            Ini.Set(Paths.LauncherIni, "visix", "console", Picked(console));
            Ini.Set(Paths.LauncherIni, "visix", "controls", Picked(controls));
            Engine.ToMenu(Picked(console), Picked(controls));
            Ini.Set(Paths.LauncherIni, "visix", "menu", "set");
            SetGame("resolution", Picked(resolution));
            SetGame("upscaler_mode", Picked(quality));
            // The first start only; afterwards the game's own menu has the word.
            if (Ini.Get(Paths.SettingsIni, "upscaler") == null)
                SetGame("upscaler", pc.RtxSeries > 0 ? "dlss" : "fsr");
            // One generator: with Intel's the game's own setting is off.
            Xess.Chosen = Picked(frames) == Xess.Value;
            SetGame("frame_generation", Picked(frames) == Xess.Value ? "off" : Picked(frames));
            string g = Ini.Get(Paths.SettingsIni, "frame_generator");
            // Below RTX 40 the DLL in bin\mfg decides: DLSS's frames with it, FSR's without. Skodar,
            // which the F10 menu lists for any card, makes none there.
            bool follow = pc.RtxSeries < 40 && (g == "dlss" || g == "fsr" || g == "skodar");
            if (g == null || g == "default" || follow) SetGame("frame_generator", Engine.Generator(pc.RtxSeries));
        }

        static void SetGame(string key, string value)
        {
            if (value != null && Ini.Get(Paths.SettingsIni, key) != value) Ini.Set(Paths.SettingsIni, "picture", key, value);
        }

        void Refresh3()
        {
            if (gameDir == "") game.Show(Theme.Bad, Say.S("pick.first", Paths.GameExe));
            else game.Show(Theme.Good, gameDir);

            string facts = (pc.Gpu == "" ? Say.S("gpu.unknown") : pc.Gpu + ", " + Math.Round(pc.VramMb / 1024.0) + " GB") +
                "  |  RAM " + Math.Round(pc.RamMb / 1024.0) + " GB";
            long free = FreeGb();
            if (!pc.Avx2) system.Show(Theme.Bad, Say.S("pc.avx2") + "  |  " + facts);
            else if (pc.RtxSeries == 0) system.Show(Theme.Warn, Say.S("pc.nortx") + "  |  " + facts);
            else if (pc.WindowsBuild > 0 && pc.WindowsBuild < 26100) system.Show(Theme.Warn, Say.S("pc.windows") + "  |  " + facts);
            else if (free >= 0 && free < 20) system.Show(Theme.Warn, Say.S("pc.disk", free) + "  |  " + facts);
            else if (pc.RamMb < 15000) system.Show(Theme.Warn, Say.S("pc.ram") + "  |  " + facts);
            else system.Show(Theme.Good, facts);
            system.Action.Enabled = pc.Nvidia;
            tips.SetToolTip(system.Body, system.Body.Text);

            Saves.Found ours = Saves.Ours();
            save.Show(ours == null ? Theme.Wait : Theme.Good, Saves.Folder + (ours == null ? "" : "  |  " + Told(ours)));
            tips.SetToolTip(save.Body, save.Body.Text);

            List<NvFile> missing = Nvidia.Missing();
            if (pc.RtxSeries == 0) { nvidia.Show(Theme.Good, Say.S("nv.unneeded")); nvidia.Action.Enabled = false; }
            else if (missing.Count == 0) { nvidia.Show(Theme.Good, Say.S("nv.ready")); nvidia.Action.Enabled = false; }
            else { nvidia.Show(Theme.Bad, Say.S("nv.missing", DownloadMb(missing))); nvidia.Action.Enabled = true; }
            tips.SetToolTip(nvidia.Body, nvidia.Body.Text);
            SetPlay();
        }

        static long DownloadMb(List<NvFile> files)
        {
            long n = 0;
            foreach (NvFile f in files) if (!(f.Folder == "streamline" && f.Name == "nvngx_dlssg.dll")) n += f.Size;
            return (n + 999999) / 1000000;
        }

        static long FreeGb()
        {
            try { return new DriveInfo(Path.GetPathRoot(Paths.Cache)).AvailableFreeSpace >> 30; }
            catch (Exception) { return -1; }
        }

        void SetPlay()
        {
            bool own = Native.Chosen, open = GameOpen();
            unlocker.Enabled = xemfg.Enabled = details.Enabled = mods.Enabled = language.Enabled = save.Second.Enabled = system.Second.Enabled = !busy && !running && !open;
            if (nvidia.Second != null) { nvidia.Second.Enabled = mods.Enabled; nvidia.Second.Text = Say.S(Sm86.Installed ? "sm86.off" : "sm86.on"); }
            if (nvidia.Third != null) { nvidia.Third.Enabled = mods.Enabled; nvidia.Third.Text = Say.S(Dlss5.Installed ? "dlss5.off" : "dlss5.on"); }
            first.Enabled = second.Enabled = !busy && !running && !open;
            foreach (ComboBox c in new[] { console, controls, resolution, quality, frames }) c.Enabled = !running && !open && making == null;
            play.Enabled = making != null || !busy && !running && !open && gameDir != "" && pc.Avx2 && (pc.RtxSeries == 0 || Nvidia.Missing().Count == 0);
            play.BackColor = play.Enabled ? Theme.Accent : Theme.Card;
            play.Text = Say.S(making != null ? "native.stop" : running || open ? "open" : own && !Native.Ready ? "native.make" : "play");
        }

        void NativeButton()
        {
            if (making != null) { StopMaking(); return; }
            if (busy || running || GameOpen()) { SetPlay(); return; }
            if (!Machine.VcRuntime()) { AskRuntime(); return; }
            try { SaveChoices(); if (Native.Ready && Mods.Count() > 0) Saves.KeepBeforeMods(); }
            catch (Exception e)
            {
                MessageBox.Show(this, Say.S("write.failed") + "\n\n" + e.Message, Native.Name, MessageBoxButtons.OK, MessageBoxIcon.Error);
                return;
            }
            if (Native.Ready) NativePlay(); else NativeMake();
        }

        /// Whoever ends that process ends its compiling too; what is made so far stays and the next time goes on there.
        void StopMaking()
        {
            Process p = making;
            if (p == null) return;
            stopped = true;
            try { p.Kill(); } catch (Exception) { }
        }

        void NativeMake()
        {
            long free = FreeGb();
            if (free >= 0 && free < Native.NeedGb)
            {
                MessageBox.Show(this, Say.S("native.disk", Native.NeedGb, free), Native.Name, MessageBoxButtons.OK, MessageBoxIcon.Warning);
                return;
            }
            if (MessageBox.Show(this, Say.S("native.ask", Native.NeedGb), Native.Name, MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            stopped = false;
            bool stepsDone = false;
            string why = null;
            int code = -1;
            Work(true, delegate {
                Directory.CreateDirectory(Native.Logs);
                using (var log = new StreamWriter(Path.Combine(Native.Logs, "hazirlik-" + DateTime.Now.ToString("yyyyMMdd-HHmmss") + ".log"), false, new UTF8Encoding(false)))
                using (Process p = Process.Start(Native.Prepare(gameDir)))
                {
                    log.AutoFlush = true;
                    making = p;
                    Ui(SetPlay);
                    string last = null;
                    for (string line; (line = p.StandardOutput.ReadLine()) != null; )
                    {
                        int pct;
                        string step = Native.Step(line, out pct);
                        if (line.StartsWith("failed: ")) why = line.Substring(8);
                        if (line.Trim() == "steps done") stepsDone = true;
                        if (step == null) { log.WriteLine(line); continue; }
                        string now = step + pct;
                        if (now == last) continue;
                        last = now;
                        log.WriteLine(line);
                        Ui(delegate { if (busy) { bar.Value = pct; status.Text = Say.S(step, pct); } });
                    }
                    p.WaitForExit();
                    code = p.ExitCode;
                }
            }, delegate {
                if (stopped) { status.Text = Say.S("native.stopped"); return; }
                if (!Native.FinishPrepare(code, stepsDone))
                {
                    MessageBox.Show(this, Say.S("native.failed", why ?? "0x" + code.ToString("X8")), Native.Name, MessageBoxButtons.OK, MessageBoxIcon.Warning);
                    return;
                }
                status.Text = Say.S("native.done");
                // Its saves are its own; those of Visix are copied, never shared.
                Saves.Found ours = Saves.Visix();
                if (ours == null || Saves.In(Path.Combine(Native.Folder, "saves")) != null) return;
                if (MessageBox.Show(this, Say.S("native.saves", Told(ours)), Native.Name, MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
                Work(false, delegate { Saves.Install(ours, Native.Data); }, delegate { status.Text = Say.S("save.done"); });
            });
        }

        void NativePlay()
        {
            string log = Path.Combine(Native.Logs, "visixhustler-" + DateTime.Now.ToString("yyyyMMdd-HHmmss") + ".log");
            Process p;
            try { Directory.CreateDirectory(Native.Logs); p = Process.Start(Native.Command(gameDir, log, pc.RtxSeries)); }
            catch (Exception e) { MessageBox.Show(this, Say.S("start.failed") + "\n\n" + e.Message, Native.Name, MessageBoxButtons.OK, MessageBoxIcon.Error); return; }
            running = true;
            status.Text = Say.S("native.starting");
            SetPlay();
            WindowState = FormWindowState.Minimized;
            var t = new Thread(delegate() {
                // It ends when the game is up, and the game goes on without it.
                p.WaitForExit();
                int code = p.ExitCode;
                for (int gone = 0; code == 0 && gone < 3; Thread.Sleep(1000)) gone = Native.Running() ? 0 : gone + 1;
                Ui(delegate {
                    running = false; status.Text = "";
                    WindowState = FormWindowState.Normal;
                    LoadChoices(); Refresh3();
                    if (code != 0) Crashed(log, code);
                });
            });
            t.IsBackground = true;
            t.Start();
        }

        void AskRuntime()
        {
            if (MessageBox.Show(this, Say.S("vc.ask", Machine.VcUrl),
                "Visix", MessageBoxButtons.YesNo, MessageBoxIcon.Warning) == DialogResult.Yes) Open(Machine.VcUrl);
        }

        void PickGame()
        {
            using (var d = new FolderBrowserDialog { Description = Say.S("pick.first", Paths.GameExe), ShowNewFolderButton = false })
            {
                if (d.ShowDialog(this) != DialogResult.OK) return;
                string dir = d.SelectedPath;
                if (!File.Exists(Path.Combine(dir, Paths.GameExe)))
                {
                    MessageBox.Show(this, Say.S("pick.wrong", Paths.GameExe) + "\n\n" + dir, "Visix", MessageBoxButtons.OK, MessageBoxIcon.Warning);
                    return;
                }
                gameDir = dir;
                File.WriteAllText(Paths.GameDirFile, dir, new UTF8Encoding(false));
                Refresh3();
            }
        }

        void Work(bool showBar, ThreadStart job, Action done)
        {
            busy = true; bar.Visible = showBar; bar.Value = 0; nvidia.Action.Enabled = false; SetPlay();
            var t = new Thread(delegate() {
                Exception error = null;
                try { job(); } catch (Exception e) { error = e; }
                Ui(delegate {
                    busy = false; making = null; bar.Visible = false; status.Text = "";
                    Refresh3();
                    if (error != null) MessageBox.Show(this, error.Message, "Visix", MessageBoxButtons.OK, MessageBoxIcon.Error);
                    else done();
                });
            });
            t.IsBackground = true;
            t.Start();
        }

        void Ui(MethodInvoker m)
        {
            try { if (IsHandleCreated) BeginInvoke(m); } catch (InvalidOperationException) { }
        }

        void Download() { Download("", null); }

        /// Asks for NVIDIA's files and takes them; `before` stands over the question, `then` runs with all of them in.
        void Download(string before, Action then)
        {
            string ask = before + Say.S("nv.ask", DownloadMb(Nvidia.Missing()), Nvidia.LicenceUrl);
            if (MessageBox.Show(this, ask, Say.S("step.nv"), MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            Work(true, delegate {
                Nvidia.Fetch(delegate(string what, int pct) {
                    Ui(delegate { if (busy) { bar.Value = Math.Min(100, pct); status.Text = Say.S("loading", what, pct); } });
                });
            }, delegate {
                status.Text = Say.S("nv.done");
                if (then != null && Nvidia.Missing().Count == 0) then();
            });
        }

        void ShaderHeap()
        {
            int mb = pc.VramMb >= 11000 ? 2048 : 1024;
            string ask = Say.S("heap.ask", mb, Say.S("readme"));
            if (MessageBox.Show(this, ask, Say.S("heap"), MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            int code = -1;
            bool declined = false;
            Work(false, delegate {
                try
                {
                    var p = new ProcessStartInfo(Paths.Engine, "nv-profile --mb " + mb) { UseShellExecute = true, Verb = "runas", WindowStyle = ProcessWindowStyle.Hidden };
                    using (Process r = Process.Start(p)) { r.WaitForExit(); code = r.ExitCode; }
                }
                catch (Win32Exception) { declined = true; }
            }, delegate {
                if (declined) status.Text = Say.S("heap.declined");
                else if (code == 0) status.Text = Say.S("heap.done", mb);
                else status.Text = Say.S("heap.failed", code);
            });
        }

        /// Said once while this window is open; the player may start all the same.
        bool ramSaid;

        bool RamGoesOn()
        {
            long free = Machine.FreeRamMb();
            if (ramSaid || !Machine.LowRam(free)) return true;
            bool on = MessageBox.Show(this, Say.S("ram.low", (free / 1024.0).ToString("0.0")), "Visix", MessageBoxButtons.YesNo, MessageBoxIcon.Warning) == DialogResult.Yes;
            ramSaid = on;
            return on;
        }

        void Play()
        {
            if (GameOpen()) { SetPlay(); return; }
            if (Paths.Source != null)
            {
                MessageBox.Show(this, Say.S("in.source", Paths.Source), "Visix", MessageBoxButtons.OK, MessageBoxIcon.Warning);
                return;
            }
            if (!Machine.VcRuntime()) { AskRuntime(); return; }
            if (!RamGoesOn()) return;
            try
            {
                foreach (string d in new[] { Paths.Cache, Paths.Data, Paths.Logs }) Directory.CreateDirectory(d);
                SaveChoices();
                if (Mods.Count() > 0) Saves.KeepBeforeMods();
            }
            catch (Exception e)
            {
                MessageBox.Show(this, Say.S("write.failed") + "\n\n" + e.Message, "Visix", MessageBoxButtons.OK, MessageBoxIcon.Error);
                return;
            }
            string log = Path.Combine(Paths.Logs, "visix-" + DateTime.Now.ToString("yyyyMMdd-HHmmss") + ".log");
            Process p;
            try { p = Process.Start(Engine.Command(gameDir, Picked(controls), Machine.StreamBudget(pc.VramMb), pc.RtxSeries, log)); }
            catch (Exception e) { MessageBox.Show(this, Say.S("start.failed") + "\n\n" + e.Message, "Visix", MessageBoxButtons.OK, MessageBoxIcon.Error); return; }
            running = true;
            status.Text = Say.S("starting");
            SetPlay();
            WindowState = FormWindowState.Minimized;
            var t = new Thread(delegate() {
                p.WaitForExit();
                int code = p.ExitCode;
                Ui(delegate {
                    running = false; status.Text = "";
                    WindowState = FormWindowState.Normal;
                    LoadChoices(); Refresh3();
                    if (code != 0) Crashed(log, code);
                });
            });
            t.IsBackground = true;
            t.Start();
        }

        void Crashed(string log, int code)
        {
            string last = "";
            try
            {
                foreach (string l in File.ReadAllLines(log))
                    if (l.StartsWith("Error") || l.Contains(" ERROR ")) last = l;
                last = Regex.Replace(last, @"\x1b\[[0-9;]*m", "");
                if (last.Length > 400) last = last.Substring(0, 400) + "...";
            }
            catch (Exception) { }
            string say = Say.S("crashed", "0x" + code.ToString("X8")) + "\n\n" + (last == "" ? "" : last + "\n\n") +
                Say.S("crashed.ask");
            if (MessageBox.Show(this, say, "Visix", MessageBoxButtons.YesNo, MessageBoxIcon.Warning) == DialogResult.Yes) ZipLogs();
        }

        void ZipLogs()
        {
            if (busy) return;
            Directory.CreateDirectory(Paths.Logs);
            int code = -1;
            // Of the program that ran last.
            bool own = Native.Installed && Native.Last(Native.Logs) > Native.Last(Paths.Logs);
            Work(false, delegate {
                var p = new ProcessStartInfo(own ? Native.Program : Paths.Engine, "zip-logs") { UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = own ? Native.Root : Paths.Root };
                if (own) Native.Env(p, gameDir);
                p.EnvironmentVariables["LARP_DATA_DIR"] = Paths.Data;
                p.EnvironmentVariables["LARP_CACHE_DIR"] = Paths.Cache;
                using (Process r = Process.Start(p)) { r.WaitForExit(); code = r.ExitCode; }
            }, delegate {
                if (code != 0) { status.Text = Say.S("logs.failed", code); return; }
                status.Text = Say.S("logs.done");
                Open(own ? Native.Logs : Paths.Logs);
            });
        }

        void Shortcut()
        {
            try
            {
                string link = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "Visix.lnk");
                dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell"));
                dynamic l = shell.CreateShortcut(link);
                l.TargetPath = Assembly.GetExecutingAssembly().Location;
                l.WorkingDirectory = Paths.Root;
                l.Save();
                status.Text = Say.S("shortcut.done");
            }
            catch (Exception e) { status.Text = Say.S("shortcut.failed", e.Message); }
        }

        void Open(string path)
        {
            try { Process.Start(new ProcessStartInfo(path) { UseShellExecute = true }); }
            catch (Exception e) { status.Text = e.Message; }
        }
    }

    /// Where the cache is, and another place for it. The main window does the rest.
    class CacheForm : Form
    {
        public string Chosen;

        public CacheForm(float s)
        {
            Func<float, int> S = delegate(float v) { return (int)(v * s); };
            Text = "Visix - " + Say.S("cache").TrimEnd('.');
            Icon = Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location);
            AutoScaleMode = AutoScaleMode.None;
            FormBorderStyle = FormBorderStyle.FixedSingle; MaximizeBox = false; MinimizeBox = false; ShowInTaskbar = false;
            StartPosition = FormStartPosition.CenterParent;
            BackColor = Theme.Back; ForeColor = Theme.Text; Font = Theme.Normal;
            ClientSize = new Size(S(620), S(232));
            var now = new Label { Text = Paths.Cache, Font = Theme.Bold, BackColor = Theme.Card, TextAlign = ContentAlignment.MiddleLeft, AutoEllipsis = true, Padding = new Padding(S(10), 0, S(10), 0) };
            now.SetBounds(S(16), S(16), S(588), S(40));
            Controls.Add(now);
            var size = new Label { ForeColor = Theme.Dim };
            size.SetBounds(S(16), S(62), S(588), S(20));
            Controls.Add(size);
            var about = new Label { Text = Say.S("cache.about"), ForeColor = Theme.Dim };
            about.SetBounds(S(16), S(88), S(588), S(88));
            Controls.Add(about);
            Action<string, int, int, bool, EventHandler> button = delegate(string text, int x, int w, bool accent, EventHandler click) {
                var b = new Button { Text = text };
                Theme.Flat(b, accent);
                b.SetBounds(S(x), S(186), S(w), S(32));
                b.Click += click;
                Controls.Add(b);
            };
            button(Say.S("cache.choose"), 16, 180, true, delegate {
                using (var d = new FolderBrowserDialog { Description = Say.S("cache.pick"), ShowNewFolderButton = true })
                {
                    if (d.ShowDialog(this) != DialogResult.OK) return;
                    Chosen = CacheFolder.In(d.SelectedPath);
                    DialogResult = DialogResult.OK;
                }
            });
            button(Say.S("cache.default"), 204, 180, false, delegate { Chosen = Paths.DefaultCache; DialogResult = DialogResult.OK; });
            button(Say.S("mods.close"), 464, 140, false, delegate { DialogResult = DialogResult.Cancel; });
            // The number of its files makes this slow.
            string dir = Paths.Cache;
            Shown += delegate {
                var t = new Thread(delegate() {
                    string said = "";
                    try
                    {
                        long n = 0;
                        foreach (long f in CacheFolder.Files(dir).Values) n += f;
                        said = Say.S("cache.size", (n / (double)(1 << 30)).ToString("0.0"), new DriveInfo(Path.GetPathRoot(dir)).AvailableFreeSpace >> 30);
                    }
                    catch (Exception) { }
                    try { if (IsHandleCreated) BeginInvoke((MethodInvoker)delegate { size.Text = said; }); } catch (InvalidOperationException) { }
                });
                t.IsBackground = true;
                t.Start();
            };
        }
    }

    /// The photos of the game's phone and photo studio: to look at and to copy out.
    class PhotosForm : Form
    {
        readonly float s;
        readonly ListView list = new ListView();
        readonly ImageList small = new ImageList();
        readonly Label none = new Label(), said = new Label();
        readonly Button phone = new Button(), studio = new Button(), open = new Button(), save = new Button();
        List<Photos.Item> shown = new List<Photos.Item>();
        /// Counts the lists shown: a picture of an earlier one is not put into this one.
        volatile int turn;

        [DllImport("uxtheme.dll", CharSet = CharSet.Unicode)]
        static extern int SetWindowTheme(IntPtr window, string app, string id);

        [DllImport("user32.dll")]
        static extern IntPtr SendMessage(IntPtr window, int message, IntPtr a, IntPtr b);

        int S(float v) { return (int)(v * s); }

        public PhotosForm(float s)
        {
            this.s = s;
            Text = "Visix - " + Say.S("photos");
            Icon = Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location);
            AutoScaleMode = AutoScaleMode.None;
            FormBorderStyle = FormBorderStyle.FixedSingle; MaximizeBox = false; MinimizeBox = false; ShowInTaskbar = false;
            StartPosition = FormStartPosition.CenterParent;
            BackColor = Theme.Back; ForeColor = Theme.Text; Font = Theme.Normal;
            ClientSize = new Size(S(760), S(560));
            Put(phone, 16, 12, 220, false, delegate { Fill(true); });
            Put(studio, 244, 12, 220, false, delegate { Fill(false); });
            small.ImageSize = new Size(Math.Min(256, S(208)), Math.Min(256, S(208)) * 9 / 16);
            small.ColorDepth = ColorDepth.Depth32Bit;
            list.SetBounds(S(16), S(54), S(728), S(424));
            list.View = View.LargeIcon; list.LargeImageList = small; list.BackColor = Theme.Card; list.ForeColor = Theme.Text;
            list.BorderStyle = BorderStyle.None; list.HideSelection = false;
            // Three to a row.
            list.HandleCreated += delegate { SetWindowTheme(list.Handle, "DarkMode_Explorer", null); SendMessage(list.Handle, 0x1035, IntPtr.Zero, (IntPtr)(S(234) | S(162) << 16)); };
            list.ItemActivate += delegate { Look(); };
            list.SelectedIndexChanged += delegate { open.Enabled = list.SelectedIndices.Count == 1; save.Enabled = list.SelectedIndices.Count > 0; };
            none.ForeColor = Theme.Dim; none.BackColor = Theme.Card; none.SetBounds(S(36), S(74), S(688), S(120));
            Controls.Add(none);
            Controls.Add(list);
            said.ForeColor = Theme.Dim; said.Text = Say.S("photos.note"); said.SetBounds(S(16), S(484), S(728), S(34)); said.AutoEllipsis = true;
            Controls.Add(said);
            Put(open, 16, 520, 150, true, delegate { Look(); }); open.Text = Say.S("photos.open");
            Put(save, 174, 520, 190, false, delegate { Copy(); }); save.Text = Say.S("photos.save");
            var folder = new Button { Text = Say.S("photos.folder") };
            Put(folder, 372, 520, 210, false, delegate {
                try { Directory.CreateDirectory(Paths.Shots); Process.Start("explorer.exe", "\"" + Paths.Shots + "\""); }
                catch (Exception e) { said.Text = e.Message; }
            });
            var close = new Button { Text = Say.S("mods.close"), DialogResult = DialogResult.OK };
            Put(close, 604, 520, 140, false, delegate { });
            CancelButton = close;
            FormClosed += delegate { turn++; };
            Shown += delegate { Fill(true); };
        }

        void Put(Button b, int x, int y, int width, bool accent, EventHandler click)
        {
            Theme.Flat(b, accent);
            b.SetBounds(S(x), S(y), S(width), S(32));
            b.Click += click;
            Controls.Add(b);
        }

        public void Fill(bool ofPhone)
        {
            int mine = ++turn;
            List<Photos.Item> phones = Photos.All(true), shots = Photos.All(false);
            shown = ofPhone ? phones : shots;
            phone.Text = Say.S("photos.phone", phones.Count); studio.Text = Say.S("photos.studio", shots.Count);
            phone.BackColor = ofPhone ? Theme.Accent : Theme.Card; studio.BackColor = ofPhone ? Theme.Card : Theme.Accent;
            open.Enabled = save.Enabled = false;
            none.Text = Say.S(ofPhone ? "photos.none.phone" : "photos.none.studio"); none.Visible = shown.Count == 0;
            list.BeginUpdate();
            list.Items.Clear();
            small.Images.Clear();
            small.Images.Add(Small(null));
            foreach (Photos.Item i in shown) list.Items.Add(new ListViewItem(i.Taken.ToString("g"), 0));
            list.EndUpdate();
            List<Photos.Item> items = shown;
            var t = new Thread(delegate() {
                for (int n = 0; n < items.Count && turn == mine; n++)
                {
                    Bitmap b;
                    using (Bitmap full = Photos.Picture(items[n])) b = full == null ? null : Small(full);
                    if (b == null) continue;
                    int at = n;
                    try
                    {
                        if (IsHandleCreated) BeginInvoke((MethodInvoker)delegate {
                            if (turn != mine) { b.Dispose(); return; }
                            small.Images.Add(b);
                            list.Items[at].ImageIndex = small.Images.Count - 1;
                        });
                    }
                    catch (InvalidOperationException) { return; }
                }
            });
            t.IsBackground = true;
            t.Start();
        }

        /// Whole and in its own shape.
        Bitmap Small(Image full)
        {
            Size to = small.ImageSize;
            var b = new Bitmap(to.Width, to.Height);
            using (Graphics g = Graphics.FromImage(b))
            {
                g.Clear(Theme.Back);
                if (full == null) return b;
                float by = Math.Min(to.Width / (float)full.Width, to.Height / (float)full.Height);
                g.InterpolationMode = InterpolationMode.HighQualityBicubic;
                g.DrawImage(full, (to.Width - full.Width * by) / 2, (to.Height - full.Height * by) / 2, full.Width * by, full.Height * by);
            }
            return b;
        }

        void Look()
        {
            if (list.SelectedIndices.Count != 1) return;
            using (var f = new PhotoForm(shown, list.SelectedIndices[0])) f.ShowDialog(this);
        }

        void Copy()
        {
            var items = new List<Photos.Item>();
            foreach (int i in list.SelectedIndices) items.Add(shown[i]);
            if (items.Count == 0) return;
            using (var d = new FolderBrowserDialog { Description = Say.S("photos.pick"), SelectedPath = Environment.GetFolderPath(Environment.SpecialFolder.MyPictures) })
            {
                if (d.ShowDialog(this) != DialogResult.OK) return;
                try { said.Text = Say.S("photos.saved", Photos.Copy(items, d.SelectedPath), d.SelectedPath); }
                catch (Exception e) { said.Text = Say.S("write.failed") + " " + e.Message; }
            }
        }
    }

    /// One photo, large. The arrow keys go to the next, Escape closes.
    class PhotoForm : Form
    {
        readonly List<Photos.Item> items;
        readonly PictureBox box = new PictureBox { Dock = DockStyle.Fill, SizeMode = PictureBoxSizeMode.Zoom, BackColor = Color.Black };
        int at;

        public PhotoForm(List<Photos.Item> items, int at)
        {
            this.items = items; this.at = at;
            Icon = Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location);
            BackColor = Color.Black; ShowInTaskbar = false; MinimizeBox = false; KeyPreview = true;
            Rectangle screen = Screen.PrimaryScreen.WorkingArea;
            ClientSize = new Size(screen.Width * 3 / 4, screen.Width * 27 / 64);
            StartPosition = FormStartPosition.CenterScreen;
            Controls.Add(box);
            KeyDown += delegate(object o, KeyEventArgs e) {
                if (e.KeyCode == Keys.Escape) Close();
                else if (e.KeyCode == Keys.Right || e.KeyCode == Keys.Down) Go(1);
                else if (e.KeyCode == Keys.Left || e.KeyCode == Keys.Up) Go(-1);
            };
            box.Click += delegate { Go(1); };
            FormClosed += delegate { if (box.Image != null) box.Image.Dispose(); };
            Go(0);
        }

        void Go(int by)
        {
            at = (at + by + items.Count) % items.Count;
            Image old = box.Image;
            box.Image = Photos.Picture(items[at]);
            if (old != null) old.Dispose();
            Text = items[at].Taken.ToString("g") + "   " + (at + 1) + " / " + items.Count;
        }
    }

    /// The player's mods, each on or off, and whether the game starts with them.
    class ModsForm : Form
    {
        readonly float s;
        readonly Panel rows = new Panel();
        readonly CheckBox wanted = new CheckBox();
        readonly ToolTip tips = new ToolTip();
        string shown;

        int S(float v) { return (int)(v * s); }

        public ModsForm(float s)
        {
            this.s = s;
            Text = "Visix - " + Say.S("mods");
            Icon = Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location);
            AutoScaleMode = AutoScaleMode.None;
            FormBorderStyle = FormBorderStyle.FixedSingle; MaximizeBox = false; MinimizeBox = false; ShowInTaskbar = false;
            StartPosition = FormStartPosition.CenterParent;
            BackColor = Theme.Back; ForeColor = Theme.Text; Font = Theme.Normal;
            ClientSize = new Size(S(620), S(468));
            wanted.Text = Say.S("mods.start"); wanted.Font = Theme.Bold; wanted.Checked = Mods.Wanted;
            wanted.SetBounds(S(20), S(12), S(580), S(28));
            wanted.CheckedChanged += delegate { Try(delegate { Mods.Wanted = wanted.Checked; }); };
            Controls.Add(wanted);
            rows.SetBounds(S(16), S(46), S(588), S(196));
            rows.BackColor = Theme.Card; rows.AutoScroll = true;
            Controls.Add(rows);
            var note = new Label { Text = Say.S("mods.note"), ForeColor = Theme.Dim };
            note.SetBounds(S(16), S(250), S(588), S(166));
            Controls.Add(note);
            var open = new Button { Text = Say.S("link.folder") }; Theme.Flat(open, false);
            open.SetBounds(S(16), S(424), S(180), S(32));
            open.Click += delegate { Try(delegate { Directory.CreateDirectory(Mods.Folder); Process.Start("explorer.exe", "\"" + Mods.Folder + "\""); }); };
            Controls.Add(open);
            var close = new Button { Text = Say.S("mods.close"), DialogResult = DialogResult.OK }; Theme.Flat(close, true);
            close.SetBounds(S(464), S(424), S(140), S(32));
            Controls.Add(close);
            AcceptButton = CancelButton = close;
            Fill();
            // Files put in with the folder open beside this window.
            Activated += delegate { Fill(); };
        }

        void Try(Action a)
        {
            try { a(); }
            catch (Exception e) { MessageBox.Show(this, e.Message, Text, MessageBoxButtons.OK, MessageBoxIcon.Warning); shown = null; Fill(); }
        }

        void Fill()
        {
            List<Mods.Item> all = Mods.All();
            string now = string.Join("|", all.ConvertAll(delegate(Mods.Item i) { return i.Path; }).ToArray()) + "|";
            if (now == shown) return;
            shown = now;
            rows.SuspendLayout();
            while (rows.Controls.Count > 0) rows.Controls[0].Dispose();
            int y = 8;
            if (all.Count == 0)
            {
                var none = new Label { Text = Say.S("mods.none", Mods.Folder), ForeColor = Theme.Dim };
                none.SetBounds(S(12), S(10), S(556), S(80));
                rows.Controls.Add(none);
            }
            foreach (Mods.Item mod in all)
            {
                Mods.Item m = mod;
                // Of a folder other than the one that "Open folder" opens: which.
                bool ours = string.Equals(Path.GetDirectoryName(m.Path), Mods.Folder, StringComparison.OrdinalIgnoreCase);
                var c = new CheckBox { Text = (m.Name + (ours ? "" : "   (" + Path.GetDirectoryName(m.Path) + ")")).Replace("&", "&&"), Checked = m.On, AutoEllipsis = true };
                c.SetBounds(S(12), S(y), S(552), S(26));
                tips.SetToolTip(c, m.Path);
                c.CheckedChanged += delegate { Try(delegate { Mods.Set(m, c.Checked); }); };
                rows.Controls.Add(c);
                y += 28;
            }
            rows.ResumeLayout();
        }
    }

    /// The options of the F10 menu, before the game starts.
    class DetailForm : Form
    {
        readonly Machine pc;
        readonly float s;
        readonly Dictionary<string, string> env;
        readonly Dictionary<Option, string> changed = new Dictionary<Option, string>();
        /// Visix Hustler's settings rather than Visix's.
        readonly bool own;
        readonly List<OptionTab> tabs;
        readonly List<Button> heads = new List<Button>();
        readonly Panel rows = new Panel();
        readonly Label about = new Label();
        readonly string screen;
        readonly ComboBox preset = new ComboBox();
        /// The console to be written, and the player's own values as a preset found them.
        string advisedConsole, aside;
        int shown = -1;

        [DllImport("uxtheme.dll", CharSet = CharSet.Unicode)]
        static extern int SetWindowTheme(IntPtr window, string app, string id);

        int S(float v) { return (int)(v * s); }

        public DetailForm(Machine pc, string controls, string screen, float s)
        {
            this.pc = pc; this.s = s; this.screen = screen;
            own = Native.Chosen;
            tabs = OptionTab.Read(own);
            env = own ? Native.Env(pc.RtxSeries) : Engine.Env("", controls, pc.RtxSeries);
            Text = (own ? Native.Name : "Visix") + " - " + Say.S("details").TrimEnd('.');
            Icon = Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location);
            AutoScaleMode = AutoScaleMode.None;
            FormBorderStyle = FormBorderStyle.FixedSingle; MaximizeBox = false; MinimizeBox = false; ShowInTaskbar = false;
            StartPosition = FormStartPosition.CenterParent;
            BackColor = Theme.Back; ForeColor = Theme.Text; Font = Theme.Normal;
            ClientSize = new Size(S(900), S(590));
            for (int i = 0; i < tabs.Count; i++)
            {
                int at = i;
                var b = new Button { Text = Say.Menu(tabs[i].Name, own), TextAlign = ContentAlignment.MiddleLeft, Padding = new Padding(S(8), 0, 0, 0) };
                Theme.Flat(b, false);
                b.SetBounds(S(16), S(16 + i * 36), S(180), S(32));
                b.Click += delegate { Show(at); };
                heads.Add(b);
                Controls.Add(b);
            }
            rows.SetBounds(S(208), S(16), S(676), S(436));
            rows.BackColor = Theme.Card; rows.AutoScroll = true;
            rows.HandleCreated += delegate { SetWindowTheme(rows.Handle, "DarkMode_Explorer", null); };
            Controls.Add(rows);
            about.ForeColor = Theme.Dim; about.SetBounds(S(208), S(460), S(676), S(74)); about.AutoEllipsis = true;
            Controls.Add(about);
            AddButton(Say.Menu("look.foot.reset_default"), 16, 180, false, delegate { ResetTab(); });
            AddButton(Say.S("cancel"), 574, 150, false, delegate { DialogResult = DialogResult.Cancel; });
            AddButton(Say.S("save"), 734, 150, true, delegate { Save(); DialogResult = DialogResult.OK; });
            // The advice and the presets are written for Visix's settings.
            if (own) { Show(0); return; }
            AddButton(Say.S("advice"), 208, 180, false, delegate { Advise(); });
            var name = new Label { Text = Say.Menu("look.preset.label"), ForeColor = Theme.Dim, AutoSize = true, Location = new Point(S(16), S(470)) };
            Controls.Add(name);
            Theme.List(preset, S(20));
            preset.SetBounds(S(16), S(490), S(180), S(26));
            foreach (string p in Consoles.Presets) preset.Items.Add(new Choice(p, Consoles.Name(p)));
            Controls.Add(preset);
            preset.SelectionChangeCommitted += delegate { Preset(); };
            EventHandler tell = delegate { about.Text = Say.Menu("look.preset.about"); };
            name.MouseEnter += tell; preset.MouseEnter += tell; preset.GotFocus += tell;
            Show(0);
        }

        void AddButton(string text, int x, int width, bool accent, EventHandler click)
        {
            var b = new Button { Text = text };
            Theme.Flat(b, accent);
            b.SetBounds(S(x), S(542), S(width), S(34));
            b.Click += click;
            Controls.Add(b);
        }

        public void Show(int tab)
        {
            shown = tab;
            for (int i = 0; i < heads.Count; i++) heads[i].BackColor = i == tab ? Theme.Accent : Theme.Card;
            rows.SuspendLayout();
            rows.AutoScrollPosition = new Point(0, 0);
            while (rows.Controls.Count > 0) rows.Controls[0].Dispose();
            int y = 10;
            foreach (KeyValuePair<string, List<Option>> section in tabs[tab].Sections)
            {
                List<Option> there = section.Value.FindAll(delegate(Option o) { return o.Shown(pc); });
                if (there.Count == 0) continue;
                var head = new Label { Text = section.Key == "look.section.untested" ? Say.S("untested") : Say.Menu(section.Key, own), Font = Theme.Bold, ForeColor = Theme.Text };
                head.SetBounds(S(14), S(y), S(630), S(22));
                rows.Controls.Add(head);
                y += 28;
                foreach (Option o in there) { AddRow(o, y); y += 32; }
                y += 10;
            }
            // Room under the last row.
            var end = new Label(); end.SetBounds(0, S(y), 1, 1); rows.Controls.Add(end);
            rows.ResumeLayout();
            about.Text = Say.S("details.note");
            ShowPreset();
        }

        bool Fixed(Option o) { return o.Fixed(env); }

        /// As it is in this window, kept or not.
        string Now(Option o) { string v; return changed.TryGetValue(o, out v) && v != null ? v : o.Value; }

        Dictionary<string, Option> byKey;
        Dictionary<string, Option> ByKey()
        {
            if (byKey == null)
            {
                byKey = new Dictionary<string, Option>();
                foreach (OptionTab t in tabs) foreach (KeyValuePair<string, List<Option>> l in t.Sections) foreach (Option o in l.Value) byKey[o.Key] = o;
            }
            return byKey;
        }

        string ActivePreset() { return Consoles.Active(ByKey(), Option.Console, Now, Fixed); }

        void ShowPreset() { if (!own) MainForm.Pick(preset, ActivePreset(), "custom"); }

        /// Every option as the console chosen has it, or as the player had them; kept with Save.
        public void Preset()
        {
            string to = MainForm.Picked(preset), now = ActivePreset();
            if (to == now) return;
            List<KeyValuePair<string, string>> values = Consoles.Values(to, aside);
            if (values == null) { ShowPreset(); about.Text = Say.Menu("look.preset.none"); return; }
            if (now == "custom") aside = Consoles.OwnText(ByKey(), Option.Console, Now);
            Option o;
            foreach (KeyValuePair<string, string> v in values)
                if (v.Key == "console") advisedConsole = Option.Console = v.Value;
                else if (ByKey().TryGetValue(v.Key, out o) && !Fixed(o)) changed[o] = v.Value == "default" && o.Usual != null ? o.Usual : v.Value;
            Show(shown);
            about.Text = Say.Menu("look.preset.set").Replace("{}", Consoles.Name(to)) + (to == "ps5-pro" ? "\n" + Say.Menu("look.preset.soft") : "");
        }

        void AddRow(Option o, int y)
        {
            var name = new Label { Text = Say.Menu(o.Label, own), ForeColor = Theme.Dim, AutoEllipsis = true, TextAlign = ContentAlignment.MiddleLeft };
            name.SetBounds(S(14), S(y), S(290), S(26));
            var c = new ComboBox();
            Theme.List(c, S(20));
            c.SetBounds(S(312), S(y), S(334), S(26));
            string now = o.Plain(Now(o));
            foreach (Choice i in o.Choices(pc.RtxSeries, now)) c.Items.Add(i);
            MainForm.Pick(c, now == "default" && o.Usual == null ? null : now, now);
            bool set = Fixed(o);
            c.Enabled = !set;
            EventHandler tell = delegate { about.Text = Say.Menu(o.About, own) + (set ? "\n" + Say.S("fixed") : ""); };
            name.MouseEnter += tell; c.MouseEnter += tell; c.GotFocus += tell;
            // The wheel moves the page, not the value under the pointer.
            c.MouseWheel += delegate(object sender, MouseEventArgs e) {
                if (c.DroppedDown) return;
                ((HandledMouseEventArgs)e).Handled = true;
                rows.AutoScrollPosition = new Point(0, Math.Max(0, -rows.AutoScrollPosition.Y - e.Delta / 2));
            };
            c.SelectionChangeCommitted += delegate { changed[o] = MainForm.Picked(c); ShowPreset(); };
            rows.Controls.Add(name);
            rows.Controls.Add(c);
        }

        /// Every option Visix has advice for, and the game's own quality settings back to the game's.
        void Advise()
        {
            Dictionary<string, string> to = Advice.For(pc, screen);
            string console = Advice.Console(pc);
            string says = Say.S(console == "series-s" ? "mode.s" : "mode.x") + "\n" + to["resolution"].Replace("x", " x ") + "\n" +
                (to["upscaler"] == "dlss" ? "NVIDIA DLSS: " : "AMD FSR: ") + Say.S("q." + to["upscaler_mode"]) + "\n" + Say.S("frames", "").Replace(" ()", "").Replace("()", "").Trim() + ": " + Say.S("off");
            if (MessageBox.Show(this, Say.S("advice.ask", pc.Gpu == "" ? Say.S("gpu.unknown") : pc.Gpu, says), Say.S("advice"), MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            foreach (OptionTab t in tabs)
                foreach (KeyValuePair<string, List<Option>> section in t.Sections)
                    foreach (Option o in section.Value)
                    {
                        string v;
                        if (Fixed(o)) continue;
                        if (to.TryGetValue(o.Key, out v)) changed[o] = v;
                        else if (o.Store == "untested") changed[o] = "default";
                    }
            advisedConsole = Option.Console = console;
            Show(shown);
        }

        void ResetTab()
        {
            if (MessageBox.Show(this, Say.Menu("look.reset.text"), Say.Menu("look.reset.title"), MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            foreach (KeyValuePair<string, List<Option>> section in tabs[shown].Sections)
                foreach (Option o in section.Value)
                    if (o.Usual != null && !Fixed(o) && o.Shown(pc)) changed[o] = o.Usual;
            Show(shown);
        }

        void Save()
        {
            if (aside != null && ActivePreset() != "custom") Consoles.PutAside(aside);
            foreach (KeyValuePair<Option, string> c in changed)
                if (c.Value != null && c.Key.Value != c.Value) c.Key.Value = c.Value;
            if (advisedConsole != null) Ini.Set(Paths.MenuIni, null, "console", advisedConsole);
        }
    }

    static class Program
    {
        [STAThread]
        static void Main()
        {
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            Say.Choose();
            if (!File.Exists(Paths.Engine))
            {
                MessageBox.Show(Say.S("engine.missing"), "Visix", MessageBoxButtons.OK, MessageBoxIcon.Error);
                return;
            }
            bool first;
            using (new Mutex(true, "VisixLauncher", out first))
            {
                if (!first) return;
                Point? at = null;
                for (bool again = true; again; )
                    using (var f = new MainForm())
                    {
                        if (at != null) { f.StartPosition = FormStartPosition.Manual; f.Location = at.Value; }
                        Application.Run(f);
                        again = f.Again;
                        at = f.Location;
                    }
            }
        }
    }
}

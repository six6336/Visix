// Run by launcher\build.ps1 -Test. With a base address, the downloads are
// taken from that server in place of NVIDIA's.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Text;

namespace Visix
{
    static class Tests
    {
        static int failed;
        static void Is(object got, object want, string what)
        {
            bool ok = Equals(got, want);
            if (!ok) failed++;
            Console.WriteLine((ok ? "ok    " : "FAIL  ") + what + (ok ? "" : ": got " + got + ", want " + want));
        }

        /// Saves as another build leaves them; what is in them says whose they are.
        static void Make(string title, string user, string mark, int containers, DateTime at)
        {
            for (int i = 0; i < containers; i++)
            {
                string v = Path.Combine(title, "saves", user, "00000000-0000-0000-0000-00007952987a", (i == 0 ? "Player~" : "SARC000" + i + "~") + "333dc56ddffd8ea0", "v" + (i + 3));
                Directory.CreateDirectory(v);
                File.WriteAllText(Path.Combine(v, "0"), mark + i);
                File.WriteAllText(Path.Combine(v, "manifest"), mark);
                File.SetLastWriteTime(Path.Combine(v, "manifest"), at.AddMinutes(i));
            }
            Directory.CreateDirectory(Path.Combine(title, "storage", "settings"));
            File.WriteAllText(Path.Combine(title, "storage", "settings", "settings.xml"), mark);
        }

        static string Mark(string title)
        {
            string s = Path.Combine(title, "saves", "0009000000000001", "00000000-0000-0000-0000-00007952987a", "SARC0001~333dc56ddffd8ea0", "v4", "0");
            string x = Path.Combine(title, "storage", "settings", "settings.xml");
            return (File.Exists(s) ? File.ReadAllText(s) : "-") + "," + (File.Exists(x) ? File.ReadAllText(x) : "-");
        }

        static bool Refused(string zip)
        {
            try { Saves.Found f = Saves.Find(zip); if (f != null) Saves.Install(f); return f == null; }
            catch (InvalidDataException) { return true; }
        }

        static void TestSaves(string dir)
        {
            string old = Path.Combine(dir, "eski s\u00fcr\u00fcm"), ours = "0009000000000001";
            string title = Path.Combine(old, "larp", "data", "7952987A");
            var day = new DateTime(2026, 12, 1, 12, 0, 0);
            Is(Saves.Ours(), null, "no saves at first");
            Make(title, ours, "one", 3, day);
            string slot = Directory.GetDirectories(Path.Combine(title, "saves", ours, "00000000-0000-0000-0000-00007952987a"))[1];
            string want = Path.Combine(title, "saves");
            foreach (string from in new[] { old, title, Path.Combine(old, "larp", "data"), want, Path.Combine(want, ours), slot, Path.Combine(slot, "v4", "manifest"), Path.Combine(title, "storage") })
            {
                Saves.Found f = Saves.Find(from);
                Is(f == null ? null : f.Dir + f.Count + f.Slots, want + "32", "saves found from " + from.Substring(dir.Length));
            }
            Is(Saves.Find(Paths.Bin), null, "none where there are none");
            Is(Saves.Install(Saves.Find(old)), null, "first saves: nothing to back up");
            Is(Mark(Saves.Folder) + Mark(title), "one1,oneone1,one", "copied, and the other build keeps its own");
            Is(Saves.Same(Saves.Find(Saves.Folder)), true, "ours are known as ours");
            Is(Saves.Ours().Last, day.AddMinutes(2), "the time played stays");

            // Of another user number, and no storage beside.
            string second = Path.Combine(dir, "ikinci", "7952987A");
            Make(second, "00090000000000AB", "two", 2, day.AddDays(1));
            Directory.Delete(Path.Combine(second, "storage"), true);
            string backup = Saves.Install(Saves.Find(second));
            Is(Mark(Saves.Folder) + "|" + Mark(backup), "two1,one|one1,-", "the user is ours; storage stays where none came");

            // Zips: of the title folder, of the saves folder alone, with a way out, and of something else.
            string z1 = Path.Combine(dir, "a.zip"), z2 = Path.Combine(dir, "b.zip"), z3 = Path.Combine(dir, "c.zip"), z4 = Path.Combine(dir, "d.zip");
            ZipFile.CreateFromDirectory(Path.Combine(old, "larp"), z1);
            backup = Saves.Install(Saves.Find(z1));
            Is(Mark(Saves.Folder) + "|" + Mark(backup), "one1,one|two1,one", "a zip of a whole build");
            ZipFile.CreateFromDirectory(Path.Combine(second, "saves"), z2);
            Saves.Install(Saves.Find(z2));
            Is(Mark(Saves.Folder), "two1,one", "a zip of what is in saves");
            string inside = "saves/" + ours + "/00000000-0000-0000-0000-00007952987a/SARC0001~333dc56ddffd8ea0/v4/";
            foreach (string bad in new[] { "../../../../../../x.txt", "a/..../x", "c:x", "x//y" })
            {
                File.Delete(z3);
                using (ZipArchive z = ZipFile.Open(z3, ZipArchiveMode.Create)) { z.CreateEntry(inside + "manifest"); z.CreateEntry(inside + bad); }
                Is(Refused(z3) + Mark(Saves.Folder), "Truetwo1,one", "refused in a zip: " + bad);
            }
            using (ZipArchive z = ZipFile.Open(z4, ZipArchiveMode.Create)) z.CreateEntry("notes.txt");
            Is(Saves.Find(z4), null, "a zip without saves");
            Is(Directory.GetDirectories(Paths.Data, "~new*").Length, 0, "nothing left behind");

            // A file of ours in use: the old saves stay whole.
            using (File.Open(Path.Combine(Saves.Folder, "storage", "settings", "settings.xml"), FileMode.Open, FileAccess.Read, FileShare.Read))
            {
                bool failed = false;
                try { Saves.Install(Saves.Find(title)); } catch (IOException) { failed = true; }
                Is(failed + Mark(Saves.Folder), "Truetwo1,one", "a failed load changes nothing");
            }
            Is(Saves.Known(old).Dir, want, "another build's saves are offered");
        }

        static void TestMenu()
        {
            foreach (string c in new[] { "mnk", "xbox", "ps", "auto" })
            {
                Engine.ToMenu("series-s", c);
                Is(Engine.MenuControls(c) + Ini.Get(Paths.MenuIni, "console"), c + "series-s", "controls kept for the game menu: " + c);
            }
            Is(Ini.Get(Paths.MenuIni, "controls"), null, "automatic leaves nothing");
            Engine.ToMenu("series-x", "xbox");
            Ini.Set(Paths.MenuIni, null, "controls", "mnk");
            Is(Engine.MenuControls("xbox"), "mnk", "changed with F10, seen here");
            Ini.Set(Paths.MenuIni, null, "controls", "pad"); Ini.Set(Paths.MenuIni, null, "prompts", "playstation");
            Is(Engine.MenuControls("mnk"), "ps", "and its prompts");
            Engine.ToMenu("series-x", "auto");
        }

        static string Text(Option o, string value)
        {
            Choice c = o.Choices(Option.Rtx).Find(delegate(Choice x) { return x.Value == value; });
            return c == null ? null : c.Text;
        }

        static void TestDefaults(Dictionary<string, Option> by)
        {
            Option.Rtx = 30; Option.VramMb = 6144; Option.Console = "series-s";
            Is(Text(by["depth_of_field"], "default"), "On (Series S and X default, PS5 Pro)", "the value, then whose default it is");
            Is(Text(by["depth_of_field"], "on"), null, "and not listed twice");
            by["depth_of_field"].Value = "on"; by["frame_rate"].Value = "30";
            Is(Text(by["depth_of_field"], "on") + by["depth_of_field"].Plain("on"), "default", "nor when it is chosen: it is the default");
            Is(Text(by["frame_rate"], "30") + by["frame_rate"].Plain("30") + Text(by["frame_rate"], "default"), "30 (Series S and X default)30", "but a value of the game's stays chosen");
            by["depth_of_field"].Value = by["frame_rate"].Value = "default";
            Is(Text(by["display_mode"], "windowed").EndsWith(" (Visix default)") && Text(by["display_mode"], "borderless").EndsWith(" (PS5 Pro)"), true, "options of the menu's file too");
            Is(Text(by["stream_budget"], ""), "4000 MB (Visix default)", "the budget of this card");
            Is(Text(by["upscaler"], "default"), "NVIDIA DLSS (Visix default, PS5 Pro)", "the upscaler of this card");
            Is(Text(by["frame_rate"], "default") + Text(by["frame_rate"], "60"), "30 (Series S and X default)60 (PS5 Pro)", "the game's own");
            Is(Text(by["directional_shadow_quality"], "default") + Text(by["directional_shadow_quality"], "high"), "Medium (Series S default)High (Series X default, PS5 Pro)", "each console's beside its value");
            Is(Text(by["volumetrics_quality"], "default"), "Custom (Series S and X default, PS5 Pro)", "a word for the game's fifth level");
            Is(Text(by["first_person_fov"], "default"), "\u224884 (Series S and X default)", "the game's own view");
            string file = Path.Combine(Path.GetDirectoryName(Paths.SettingsIni), "defaults_series-s.ini");
            File.WriteAllText(file, "# x\ntree_quality = low\ntree_tessellation_enabled = off\nframe_rate = 60\n");
            Is(Text(by["tree_quality"], "default") + Text(by["frame_rate"], "default"), "Low (Series S default)60 (Series S default, PS5 Pro)", "what a start read goes first");
            File.WriteAllText(file, "water_quality = 4\nambient_lighting_quality = low\n");
            Is(Text(by["water_quality"], "default") + Text(by["ambient_lighting_quality"], "default"), "Custom (Series S and X default, PS5 Pro)Low (Series S default)", "an older file's number too");
            File.Delete(file);
            string bad = "";
            foreach (string code in Say.Codes)
                foreach (string console in new[] { "series-s", "series-x" })
                {
                    Say.Code = code; Option.Console = console;
                    foreach (Option o in by.Values)
                    {
                        List<Choice> all = o.Choices(50);
                        int plain = 0;
                        foreach (Choice c in all)
                        {
                            if (c.Text.StartsWith("*") || c.Text.Contains("()") || c.Text.StartsWith("look.") || c.Text.Trim() == "" || c.Text.StartsWith(Say.Menu("menu.value.default"), StringComparison.OrdinalIgnoreCase)) bad += code + ":" + o.Key + "=" + c.Text + " ";
                            if (c.Text.EndsWith(")")) plain++;
                            if (all.FindAll(delegate(Choice x) { return x.Text == c.Text; }).Count > 1) bad += code + ":" + o.Key + " twice " + c.Text + " ";
                        }
                        // The four no console's value is known of before the first start.
                        if (plain == 0 && o.Key != "ambient_lighting_quality" && o.Key != "particle_lighting_quality" && o.Key != "hair_quality" && o.Key != "terrain_quality") bad += code + ":" + o.Key + " nobody's ";
                    }
                }
            Say.Code = "en"; Option.Console = "series-s";
            Is(bad, "", "no value is only a default: each says whose it is");
            TestPresets(by);
            foreach (long mb in new long[] { 0, 6144, 8188, 12288 })
                foreach (int rtx in new[] { 0, 30, 50 })
                {
                    Option.Rtx = rtx;
                    foreach (KeyValuePair<string, string> r in Advice.For(new Machine { VramMb = mb, Gpu = rtx == 0 ? "" : "NVIDIA GeForce RTX " + rtx + "60" }, "1920x1080"))
                        if (!by.ContainsKey(r.Key) || r.Value != "default" && !by[r.Key].Choices(rtx).Exists(delegate(Choice c) { return c.Value == by[r.Key].Plain(r.Value); }) &&
                            !(r.Key == "texture_detail" && r.Value == "full")) bad += rtx + ":" + r.Key + "=" + r.Value + " ";
                }
            Is(bad, "", "advice is of values there are");
            var laptop = new Machine { VramMb = 5994, Gpu = "NVIDIA GeForce RTX 3060 Laptop GPU" };
            Is(Advice.Console(laptop) + Advice.For(laptop, "2560x1440")["resolution"] + Advice.For(laptop, "x")["frame_generator"], "series-s1920x1080fsr", "advice for 6 GB");
            Is(by["upscaler_mode"].Choices(30).Exists(delegate(Choice c) { return c.Value == "ultra performance"; }), true, "Ultra Performance is there");
        }

        static void TestPresets(Dictionary<string, Option> by)
        {
            var now = new Dictionary<string, string>();
            foreach (Option o in by.Values) now[o.Key] = o.Usual ?? "default";
            Func<Option, string> value = delegate(Option o) { return now[o.Key]; };
            Func<Option, bool> none = delegate(Option o) { return false; };
            string console = "series-x", lost = "";
            foreach (Consoles.Row r in Consoles.Rows)
                if (!by.ContainsKey(r.Key)) lost += r.Key + " ";
                else foreach (string p in new[] { "series-s", "series-x", "ps5-pro" })
                    if (Consoles.Wants(p, r) != "default" && r.Kind != "label" && !by[r.Key].Values.Exists(delegate(Choice c) { return c.Value == Consoles.Wants(p, r); })) lost += p + ":" + r.Key + " ";
            Is(lost, "", "a preset sets options there are to values they have");
            now["heat_haze"] = "on";
            Is(Consoles.Active(by, console, value, none), "custom", "the player's own");
            string own = Consoles.OwnText(by, console, value);
            Action<string, string> set = delegate(string p, string aside) {
                foreach (KeyValuePair<string, string> v in Consoles.Values(p, aside))
                    if (v.Key == "console") console = v.Value; else now[v.Key] = v.Value;
            };
            Is(Consoles.Name("ps5-pro"), "PS5 Pro (by feroz)", "the preset names its author");
            foreach (string p in new[] { "ps5-pro", "series-s", "series-x", "ps5-pro" })
            {
                set(p, null);
                Is(Consoles.Active(by, console, value, none), p, "set and seen: " + p);
            }
            Is(now["bvh_quality"] + now["screen_edges"] + now["resolution"] + now["frame_rate"] + now["upscaler_mode"] + now["background_fps"] + console, "ultrastill3840x216060quality60series-x", "as the file has them");
            now["resolution"] = "1920x1080";
            Is(Consoles.Active(by, console, value, none), "ps5-pro", "the size is the player's");
            now["tree_quality"] = "default";
            Is(Consoles.Active(by, console, value, none), "ps5-pro", "the same value by default");
            now["tree_quality"] = "high";
            Is(Consoles.Active(by, console, value, none), "custom", "one other value");
            Is(Consoles.Values("custom", null) == null, true, "nothing put aside yet");
            Consoles.PutAside(own);
            set("custom", null);
            Is(Consoles.OwnText(by, console, value), own, "the player's own come back");
            File.Delete(Path.Combine(Path.GetDirectoryName(Paths.SettingsIni), "custom_preset.ini"));
        }

        static string Sha(string text)
        {
            using (var h = System.Security.Cryptography.SHA256.Create())
                return BitConverter.ToString(h.ComputeHash(Encoding.UTF8.GetBytes(text))).Replace("-", "").ToLowerInvariant();
        }

        /// XeMFG put in place, refused and taken away, with small files of our own in place of the real.
        static void TestXemfg(string game)
        {
            NvFile[] real = Xemfg.All;
            string web = Path.Combine(Paths.Root, "web"), near = Path.Combine(Paths.Bin, "OptiScaler");
            Directory.CreateDirectory(web); Directory.CreateDirectory(near);
            string bases = new Uri(web).AbsoluteUri + "/", dllBase = Xemfg.DllBase, intelBase = Xemfg.IntelBase;
            Action<string, int> quiet = delegate(string w, int pct) { };
            try
            {
                Is(real.Length == 3 && real[2].Name == "mfgunlock-standalone.dll" && Xemfg.DllBase.StartsWith(Xemfg.Page + "/releases/"), true, "xemfg: from its author's release");
                Xemfg.All = new[] { new NvFile("", "libxess_fg.dll", 3, Sha("fg1"), false), new NvFile("", "libxell.dll", 3, Sha("ll1"), false),
                    new NvFile("mfg", "mfgunlock-standalone.dll", 4, Sha("mod1"), false) };
                Xemfg.DllBase = Xemfg.IntelBase = bases;
                string fg = Path.Combine(Paths.Bin, "libxess_fg.dll"), ll = Path.Combine(Paths.Bin, "libxell.dll");
                File.WriteAllText(Path.Combine(near, "libxess_fg.dll"), "fg1");
                File.WriteAllText(Path.Combine(web, "libxell.dll"), "ll1");
                File.WriteAllText(Path.Combine(web, "mfgunlock-standalone.dll"), "modX");
                File.WriteAllText(ll, "own");
                string no = "";
                try { Xemfg.Fetch(50, quiet); } catch (Exception e) { no = e.Message; }
                Is(no.Contains("SHA256") && !Xemfg.Installed && !File.Exists(fg) && File.ReadAllText(ll) == "own", true, "xemfg: a wrong file is refused and nothing is touched");
                Is(Directory.GetFiles(Engine.MfgFolder).Length, 0, "xemfg: and nothing is left behind");
                foreach (int rtx in new[] { 0, 20, 30, 40, 50 })
                    Is(Engine.Env(game, "auto", rtx).ContainsKey("LARP_MFG_UNLOCKER_DLL"), false, "xemfg: not asked for on " + rtx);
                Is(Engine.NeedsXemfg(40, null) && Engine.NeedsXemfg(40, "skodar") && !Engine.NeedsXemfg(40, "fsr") && !Engine.NeedsXemfg(50, "skodar") && !Engine.NeedsXemfg(30, "skodar"), true, "xemfg: without it 40 stays at 2x");
                File.WriteAllText(Path.Combine(web, "mfgunlock-standalone.dll"), "mod1");
                Xemfg.Fetch(30, quiet);
                Is(Xemfg.Installed && File.ReadAllText(fg) == "fg1" && File.ReadAllText(ll) == "ll1", true, "xemfg: put in place, Intel's from near and web");
                Is(Nvidia.Missing().Count > 0 ? Xemfg.Said() : "", "xe.nvidia", "xemfg: not called ready without NVIDIA's files");
                NvFile[] nv = Nvidia.All;
                try { Nvidia.All = new NvFile[0]; Is(Xemfg.Said(), "xe.ready", "xemfg: ready with them"); }
                finally { Nvidia.All = nv; }
                Is(Ini.Get(Xemfg.Settings, "XmxGenerator") + Ini.Get(Xemfg.Settings, "Selected") + Ini.Get(Xemfg.CoreSettings, "EarlyLoad"), "1DLSSG1", "xemfg: its first settings");
                foreach (int rtx in new[] { 0, 20, 30, 40, 50 })
                    Is(Engine.Env(game, "auto", rtx)["LARP_MFG_UNLOCKER_DLL"], Xemfg.Dll, "xemfg: loaded on " + rtx);
                Is(Engine.Generator(50) + Engine.Generator(30) + Engine.Generator(0), "skodardlssfsr", "xemfg: generators");
                Is(Engine.NeedsXemfg(40, "skodar"), false, "xemfg: with it 3x is there on 40");
                // Intel XeSS alone, with XeMFG there too: the same files, each in its own folder.
                Is(Xess.Installed || Xess.Chosen || Engine.Env(game, "auto", 40).ContainsKey("LARP_XESS_FG"), false, "xess: nothing of it unasked");
                Is(Xess.DownloadMb(), 0L, "xess: XeMFG's files save the download");
                Xess.Fetch(quiet);
                Is(Xess.Installed && !Xess.Chosen, true, "xess: there, and not chosen by that");
                Xess.Chosen = true;
                foreach (int rtx in new[] { 0, 30, 40, 50 })
                {
                    Dictionary<string, string> e = Engine.Env(game, "auto", rtx);
                    Is(e["LARP_XESS_FG"] == "2" && !e.ContainsKey("LARP_MFG_UNLOCKER") && !e.ContainsKey("LARP_MFG_UNLOCKER_DLL"), true, "xess: alone on " + rtx);
                }
                Xess.Chosen = false;
                Is(Engine.Env(game, "auto", 40).ContainsKey("LARP_XESS_FG") || !Engine.Env(game, "auto", 40).ContainsKey("LARP_MFG_UNLOCKER"), false, "xess: and off again");
                Ini.Set(Xemfg.Settings, "DLSSG", "XmxGenerator", "0");
                Xemfg.Remove();
                Is(!Xemfg.Installed && !File.Exists(fg) && File.ReadAllText(ll) == "own" && File.Exists(Path.Combine(near, "libxess_fg.dll")), true, "xemfg: taken away, the player's own back");
                Is(Xemfg.Said(), "mfg.gone", "xemfg: and not called ready");
                Is(Xess.Installed, true, "xess: its files stay when XeMFG goes");
                Directory.Delete(Path.Combine(Paths.Bin, "xess"), true); Xess.Chosen = true;
                Is(Xess.Chosen, false, "xess: not without its files");
                Xess.Chosen = false; File.Delete(Path.Combine(near, "libxess_fg.dll"));
                File.WriteAllText(Path.Combine(web, "libxess_fg.dll"), "fgX"); no = "";
                try { Xess.Fetch(quiet); } catch (Exception e) { no = e.Message; }
                Is(no.Contains("SHA256") && Directory.GetFiles(Path.Combine(Paths.Bin, "xess")).Length == 0, true, "xess: a wrong file is refused");
                File.WriteAllText(Path.Combine(near, "libxess_fg.dll"), "fg1"); File.Delete(Path.Combine(web, "libxess_fg.dll"));
                Directory.Delete(Path.Combine(Paths.Bin, "xess"), true);
                File.WriteAllText(fg, "fg1"); File.Delete(Xemfg.CoreSettings);
                Xemfg.Fetch(50, quiet);
                Is(Ini.Get(Xemfg.Settings, "XmxGenerator"), "0", "xemfg: the player's setting stays");
                Is(File.Exists(Xemfg.CoreSettings), false, "xemfg: early loading only on 20 and 30");
                Xemfg.Remove();
                Is(File.Exists(fg) && Engine.Generator(30) == "fsr", true, "xemfg: a file it did not put there stays");
                File.Delete(fg); File.Delete(ll);
            }
            finally { Xemfg.All = real; Xemfg.DllBase = dllBase; Xemfg.IntelBase = intelBase; }
        }

        /// The second program: its folder, variables, lines and saves. `echo` stands in for darner.exe.
        /// The accelerator for RTX 20 and 30: only the right file, only what is needed of it, only on those cards.
        static void TestSm86(string game)
        {
            NvFile real = Sm86.Zip; string from = Sm86.Base;
            string web = Path.Combine(Paths.Root, "web86"), src = Path.Combine(web, "src"), zip = Path.Combine(web, "p.zip");
            Action<string, int> quiet = delegate(string w, int pct) { };
            try
            {
                Is(Sm86.Base.StartsWith(Sm86.Page + "/releases/") && real.Sha256.Length == 64, true, "sm86: from its author's release");
                Directory.CreateDirectory(Path.Combine(src, "dlssg_sm86", "rr")); Directory.CreateDirectory(Path.Combine(src, "alternatives"));
                foreach (string f in new[] { "version.dll", "LICENSE.md", "dlssg_sm86.ini", "x.html", @"alternatives\d3d12.dll", @"dlssg_sm86\rr\k.dll" }) File.WriteAllText(Path.Combine(src, f), f);
                System.IO.Compression.ZipFile.CreateFromDirectory(src, zip);
                Sm86.Base = new Uri(web).AbsoluteUri + "/";
                Sm86.Zip = new NvFile("sm86.part", "p.zip", new FileInfo(zip).Length, Sha("other"), false);
                string no = "";
                try { Sm86.Fetch(quiet); } catch (Exception e) { no = e.Message; }
                Is(no.Contains("SHA256") && !Directory.Exists(Sm86.Folder) && !Directory.Exists(Path.Combine(Paths.Bin, "sm86.part")), true, "sm86: a wrong file is refused and nothing stays");
                Sm86.Zip = new NvFile("sm86.part", "p.zip", new FileInfo(zip).Length, Nvidia.Digest(zip), false);
                Sm86.Fetch(quiet);
                var got = new List<string>(CacheFolder.Files(Sm86.Folder).Keys); got.Sort(StringComparer.Ordinal);
                Is(string.Join(",", got.ToArray()), @"LICENSE.md,dlssg_sm86.ini,dlssg_sm86\rr\k.dll,version.dll", "sm86: only what is needed");
                Is(Ini.Get(Sm86.Settings, "Enabled") + File.ReadAllText(Sm86.Settings).Contains("Mode=Mixed") + File.ReadAllText(Sm86.Settings).Contains("Mode=Auto-INT8"), "0TrueTrue", "sm86: its frame generation off, the precise modes");
                string on = "";
                foreach (int rtx in new[] { 0, 20, 30, 40, 50 }) if (Engine.Env(game, "auto", rtx).ContainsKey("LARP_SM86_DLL")) on += rtx + " ";
                Is(on, "20 30 40 50 ", "sm86: on all RTX cards (20-50)");
                string nativeOn = "";
                foreach (int rtx in new[] { 0, 20, 30, 40, 50 }) if (Native.Env(rtx).ContainsKey("DARNER_SM86_DLL")) nativeOn += rtx + " ";
                Is(nativeOn, "20 30 40 50 ", "sm86: in Hustler on all RTX cards (20-50)");
                string dll = Path.Combine(Engine.MfgFolder, "MFGUnlocker.dll");
                File.WriteAllText(dll, "");
                Is(Engine.Env(game, "auto", 30).ContainsKey("LARP_SM86_DLL"), false, "sm86: not beside MFG Unlocker");
                Is(Native.Env(30).ContainsKey("DARNER_SM86_DLL"), false, "sm86: not beside MFG Unlocker in Hustler");
                File.Delete(dll);
                Sm86.Remove();
                Is(Sm86.Installed || Engine.Env(game, "auto", 30).ContainsKey("LARP_SM86_DLL"), false, "sm86: taken away");
                Is(Machine.DriverOf("32.0.16.2147") + " " + Machine.DriverOf("31.0.15.6094") + " " + Machine.DriverOf(null), "62147 56094 0", "the driver's number");
            }
            finally { Sm86.Zip = real; Sm86.Base = from; }
        }

        static void TestCache(string dir)
        {
            string old = Paths.DefaultCache, other = Path.Combine(dir, "disk; # iki"), to = CacheFolder.In(other);
            Is(Paths.Cache, old, "cache: beside the program at first");
            Is(to + "|" + CacheFolder.In(to) + "|" + CacheFolder.In("C:\\"), other + @"\VisixCache|" + other + @"\VisixCache|C:\VisixCache", "cache: a folder of its own");
            foreach (string d in new[] { old, to }) if (Directory.Exists(d)) Directory.Delete(d, true);
            Directory.CreateDirectory(Path.Combine(old, "pipelines", "a")); Directory.CreateDirectory(Path.Combine(old, "empty"));
            File.WriteAllText(Path.Combine(old, "pipelines", "a", "1.bin"), "one"); File.WriteAllText(Path.Combine(old, "2.bin"), "two2");
            Is(CacheFolder.Problem(old, Path.Combine(old, "x")) != null && CacheFolder.Problem(old, old) != null && CacheFolder.Problem(old, @"\\server\share\VisixCache") != null, true, "cache: not in itself, not on the network");
            Is(CacheFolder.Problem(old, to) == null && !CacheFolder.Holds(to), true, "cache: an empty folder will do");
            int last = 0;
            Dictionary<string, long> copied = CacheFolder.Copy(old, to, delegate(int pct) { last = pct; });
            Is(copied.Count + " " + last + " " + File.ReadAllText(Path.Combine(to, "pipelines", "a", "1.bin")) + File.Exists(Path.Combine(old, "2.bin")) + Directory.Exists(to + ".part"), "2 100 oneTrueFalse", "cache: copied, the old one stays");
            Is(Paths.Cache + "|" + Engine.Env("", "auto", 50)["LARP_CACHE_DIR"], to + "|" + to, "cache: used there, with ; and # in its name");
            File.WriteAllText(Path.Combine(old, "mine.txt"), "x");
            CacheFolder.Drop(old, copied);
            Is(string.Join(",", new List<string>(CacheFolder.Files(old).Keys).ToArray()) + Directory.Exists(Path.Combine(old, "pipelines")), "mine.txtFalse", "cache: only what was copied is deleted");
            Is(CacheFolder.Holds(to), true, "cache: the new one is whole");
            CacheFolder.Use(old);
            Is(Paths.Cache == old && !File.Exists(Paths.CacheDirFile), true, "cache: and back");
            Directory.Delete(to, true); File.Delete(Path.Combine(old, "mine.txt"));
        }

        static void TestPhotos(string dir)
        {
            string store = Path.Combine(Paths.Data, Paths.TitleId, "storage"), own = Path.Combine(Native.Folder, "storage"), copies = Path.Combine(dir, "copies");
            foreach (string d in new[] { store, own, copies, Paths.Shots }) Directory.CreateDirectory(d);
            byte[] jpeg;
            using (var b = new System.Drawing.Bitmap(96, 54)) using (var m = new MemoryStream()) { b.Save(m, System.Drawing.Imaging.ImageFormat.Jpeg); jpeg = m.ToArray(); b.Save(Path.Combine(Paths.Shots, "Visix_a.png")); }
            var whole = new byte[396 + jpeg.Length + 500];
            Array.Copy(jpeg, 0, whole, 396, jpeg.Length);
            var at = new DateTime(2026, 12, 19, 12, 2, 43);
            foreach (string f in new[] { "GA411_1250618314", "GA412_-5", "GA811_1250618314", "GA4x", "other" }) { File.WriteAllBytes(Path.Combine(store, f), whole); File.SetLastWriteTime(Path.Combine(store, f), at); }
            File.WriteAllBytes(Path.Combine(own, "GA411_7"), new byte[600]);
            List<Photos.Item> phone = Photos.All(true), studio = Photos.All(false);
            Is(phone.Count + " " + studio.Count, "3 1", "photos: each once, of both programs");
            List<Photos.Item> good = phone.FindAll(delegate(Photos.Item i) { return i.Path.StartsWith(store); });
            Is(Convert.ToBase64String(Photos.Bytes(good[0])) == Convert.ToBase64String(jpeg), true, "photos: the JPEG inside, whole");
            using (System.Drawing.Bitmap p = Photos.Picture(good[0])) Is(p.Width + "x" + p.Height, "96x54", "photos: it opens");
            Is(Photos.Picture(phone.Find(delegate(Photos.Item i) { return i.Path.StartsWith(own); })) == null, true, "photos: a file without a picture is no error");
            phone.AddRange(studio);
            Is(Photos.Copy(phone, copies), 3, "photos: copied");
            Is(File.Exists(Path.Combine(copies, "Visix_phone_2026-12-19_12-02-43.jpg")) && File.Exists(Path.Combine(copies, "Visix_phone_2026-12-19_12-02-43_2.jpg")) && File.Exists(Path.Combine(copies, "Visix_a.png")), true, "photos: none written over");
            Is(File.ReadAllBytes(Path.Combine(store, "GA411_1250618314")).Length, whole.Length, "photos: the game's files stay");
            Is(Engine.Env("", "auto", 0)["LARP_SCREENSHOT_DIR"], Paths.Shots, "photos: the studio's folder");
            foreach (string d in new[] { store, own, Paths.Shots }) Directory.Delete(d, true);
        }

        static void TestMods(string game)
        {
            Func<string> list = delegate {
                return string.Join(",", Mods.In(new[] { Mods.Folder, Path.Combine(Paths.Bin, "mods") }).ConvertAll(delegate(Mods.Item i) { return i.Name + (i.On ? "+" : "-"); }).ToArray());
            };
            Is(list(), "", "mods: none, and no folder made");
            Is(Directory.Exists(Mods.Folder), false, "mods: looking makes no folder");
            Directory.CreateDirectory(Mods.Folder); Directory.CreateDirectory(Path.Combine(Paths.Bin, "mods"));
            foreach (string f in new[] { "a.dll", "B.ASI", "c.dll.off", "readme.txt", "d.ini.off" }) File.WriteAllText(Path.Combine(Mods.Folder, f), f);
            File.WriteAllText(Path.Combine(Paths.Bin, "mods", "e.asi"), "");
            Is(list(), "a.dll+,B.ASI+,c.dll-,e.asi+", "mods: the libraries of each folder, and no other file");
            List<Mods.Item> all = Mods.In(new[] { Mods.Folder });
            Mods.Set(all[0], false); Mods.Set(all[2], true); Mods.Set(all[1], true);
            Is(list(), "a.dll-,B.ASI+,c.dll+,e.asi+", "mods: one off, one on");
            Is(all[0].Name + File.ReadAllText(Path.Combine(Mods.Folder, "a.dll.off")) + File.ReadAllText(Path.Combine(Mods.Folder, "c.dll")), "a.dlla.dllc.dll.off", "mods: the files themselves stay");
            File.WriteAllText(Path.Combine(Mods.Folder, "a.dll"), "new");
            bool refused = false;
            try { Mods.Set(all[0], true); } catch (IOException) { refused = true; }
            Is(refused && File.ReadAllText(Path.Combine(Mods.Folder, "a.dll")) == "new", true, "mods: a newer file of the name is not written over");
            Is(Mods.Wanted && !Engine.Env(game, "auto", 50).ContainsKey("LARP_NO_MODS") && Mods.Count() >= 4, true, "mods: loaded unless the player says no");
            Mods.Wanted = false;
            var p = new ProcessStartInfo("x"); Native.Env(p, game);
            Is(Engine.Env(game, "auto", 50)["LARP_NO_MODS"] + p.EnvironmentVariables["DARNER_NO_MODS"] + Mods.Count(), "110", "mods: a start without them, in both programs");
            Mods.Wanted = true;
            p = new ProcessStartInfo("x"); Native.Env(p, game);
            Is(p.EnvironmentVariables.ContainsKey("DARNER_NO_MODS"), false, "mods: and with them again");
            string kept = Saves.KeepBeforeMods();
            Is(kept != null && Mark(kept) == Mark(Saves.Folder) && Mark(kept) != "-,-", true, "mods: the saves are copied first");
            Is(Saves.KeepBeforeMods(), null, "mods: once a day");
            Is(Directory.GetDirectories(Paths.Data, "~mods*").Length, 0, "mods: nothing half made is left");
            Directory.Delete(Mods.Folder, true); Directory.Delete(Path.Combine(Paths.Bin, "mods"), true);
        }

        static void TestNative(string game, string echo)
        {
            Is(Native.Installed || Native.Ready || Native.Running(), false, "native: none in a package without it");
            Directory.CreateDirectory(Path.Combine(Native.Root, "native")); Directory.CreateDirectory(Native.Logs);
            File.Copy(echo, Native.Program, true);
            Is(Native.Installed && !Native.Ready, true, "native: there, with nothing made");
            string log = Path.Combine(Native.Logs, "x.log"), said;
            using (Process p = Process.Start(Native.Command(game, log))) { p.WaitForExit(); Is(p.ExitCode, 7, "native: exit code"); }
            said = File.ReadAllText(log, Encoding.UTF8);
            Is(said.Contains("[run][" + Path.Combine(game, Paths.GameExe) + "][--execute]"), true, "native: arguments");
            Is(said.Contains("DARNER_DATA_DIR=" + Native.Data) && said.Contains("DARNER_CACHE_DIR=" + Native.Cache) && said.Contains("DARNER_GAME_DIR=" + game)
                && !said.Contains("DARNER_ENGINE="), true, "native: variables");
            using (Process p = Process.Start(Native.Prepare(game)))
            {
                said = p.StandardOutput.ReadToEnd(); p.WaitForExit();
                Is(said.Contains("[native-ready][" + Path.Combine(game, Paths.GameExe) + "]") && said.Contains("DARNER_HOME=" + Native.Root), true, "native: the making is asked for");
            }
            int pct;
            Is(Native.Step("step 1 1 native.step.programs 40 200", out pct) + pct, "native.pack20", "native: a line of the pack");
            Is(Native.Step("step 1 1 preload.step.build 7 7 12 12", out pct) + pct, "native.pipes100", "native: a line of the pipelines");
            Is(Native.Step("step 1 1 native.step.programs 0 0", out pct) + pct, "native.pack0", "native: before the first number");
            Is(Native.Step("native         made", out pct) == null && Native.Step("step x", out pct) == null, true, "native: other lines");
            File.WriteAllText(Native.Pack, ""); Is(Native.Ready, false, "native: a pack alone is not all");
            Is(Native.FinishPrepare(1, true), false, "native: non-zero exit is not ready");
            Is(Native.FinishPrepare(0, false), false, "native: exit 0 without steps done is not ready");
            Is(Native.FinishPrepare(0, true), true, "native: exit 0 with steps done marks fresh install ready");
            Is(Native.Ready, true, "native: ready");
            Ini.Set(Paths.MenuIni, null, "console", "series-s");
            Native.Keep("series-s", "mnk", "1920x1080", "native", "off", "tr", 50);
            Is(Ini.Get(Native.MenuIni, "language") + Ini.Get(Native.MenuIni, "console") + Ini.Get(Native.MenuIni, "controls") + Ini.Get(Native.MenuIni, "prompts"), "trseries-smnkkeys", "native: the menu's file");
            Is(Ini.Get(Native.SettingsIni, "resolution") + Ini.Get(Native.SettingsIni, "upscaler_mode") + Ini.Get(Native.SettingsIni, "upscaler") + Ini.Get(Native.SettingsIni, "frame_generation") + Ini.Get(Native.SettingsIni, "frame_generator"),
                "1920x1080nativedlssoffdlss", "native: the settings' file");
            Is(Ini.Get(Native.SettingsIni, "heat_haze") + Ini.Get(Native.SettingsIni, "weather"), "offrain", "native: heat haze off and rain, the first time");
            Ini.Set(Native.SettingsIni, "picture", "heat_haze", "default"); Ini.Set(Native.SettingsIni, "picture", "weather", "varied");
            Is(Native.Command(game, log).EnvironmentVariables.ContainsKey("DARNER_WEATHER_FIX"), false, "native: no weather fix beside every weather in turn");
            Is(Native.Command(game, log).EnvironmentVariables["DARNER_RAIN_FIX"], "1", "native: rain fix still on with varied weather");
            Ini.Set(Native.SettingsIni, "picture", "weather", "game");
            Is(Native.Command(game, log).EnvironmentVariables.ContainsKey("DARNER_RAIN_FIX"), false, "native: rain fix off when weather=game");
            Ini.Set(Native.SettingsIni, "picture", "weather", "default");
            Is(Native.Command(game, log).EnvironmentVariables["DARNER_WEATHER_FIX"] + Native.Command(game, log).EnvironmentVariables["DARNER_RAIN_FIX"], "11", "native: weather and rain fixes on by default");
            // Hustler RTX 40 built-in MFG unlocker and RTX 20/30 external MFG unlocker.
            Is(Native.Command(game, log, 40).EnvironmentVariables["DARNER_MFG_UNLOCKER"], "1", "native: RTX 40 built-in MFG unlocker enabled");
            Is(Native.Command(game, log, 40).EnvironmentVariables.ContainsKey("DARNER_MFG_UNLOCKER_DLL"), false, "native: RTX 40 without external DLL leaves DLL unset");
            Directory.CreateDirectory(Engine.MfgFolder);
            string mfgDll = Path.Combine(Engine.MfgFolder, MfgUnlocker.Dll);
            File.WriteAllText(mfgDll, "x");
            Is(Native.Command(game, log, 30).EnvironmentVariables["DARNER_MFG_UNLOCKER"] + "|" + Native.Command(game, log, 30).EnvironmentVariables["DARNER_MFG_UNLOCKER_DLL"],
                "1|" + mfgDll, "native: RTX 30 MFG Unlocker wired to DARNER_MFG_UNLOCKER_DLL");
            File.Delete(mfgDll);
            Ini.Set(Native.SettingsIni, "picture", "upscaler", "fsr"); Ini.Set(Native.SettingsIni, "picture", "frame_generator", "mvfg"); Ini.Set(Native.SettingsIni, "picture", "gamma", "15");
            string before = File.Exists(Paths.SettingsIni) ? File.ReadAllText(Paths.SettingsIni) : "", menu = File.ReadAllText(Paths.MenuIni);
            Native.Keep("series-x", "ps", "2560x1440", "quality", "2x", "de", 50);
            Is(Ini.Get(Native.SettingsIni, "upscaler") + Ini.Get(Native.SettingsIni, "frame_generator") + Ini.Get(Native.SettingsIni, "gamma") + Ini.Get(Native.MenuIni, "language"), "fsrmvfg15tr", "native: what was chosen in its menu stays");
            Is(Engine.MenuControls(null, Native.MenuIni) + Ini.Get(Native.MenuIni, "console"), "psseries-x", "native: read back");
            Is(Ini.Get(Native.SettingsIni, "heat_haze") + Ini.Get(Native.SettingsIni, "weather"), "defaultdefault", "native: only once");
            Is((File.Exists(Paths.SettingsIni) ? File.ReadAllText(Paths.SettingsIni) : "") == before && File.ReadAllText(Paths.MenuIni) == menu, true, "native: nothing of it in Visix's files");
            Is(Native.Generator(50) + Native.Generator(30) + Native.Generator(0), "dlssfsrfsr", "native: generators");
            // Intel XeSS in Hustler: DARNER_XESS_PATH only with both files, picking and leaving XeSS, classic untouched.
            string xessDir = Path.Combine(Paths.Bin, "xess");
            if (Directory.Exists(xessDir)) Directory.Delete(xessDir, true);
            Is(Native.Env().ContainsKey("DARNER_XESS_PATH"), false, "native xess: no path without files");
            Directory.CreateDirectory(xessDir);
            File.WriteAllText(Path.Combine(xessDir, "libxess_fg.dll"), "fg");
            Is(Native.Env().ContainsKey("DARNER_XESS_PATH"), false, "native xess: no path with only one file");
            File.WriteAllText(Path.Combine(xessDir, "libxell.dll"), "ll");
            Is(Native.Env()["DARNER_XESS_PATH"], xessDir, "native xess: path set when both files exist");
            Xess.Chosen = false;
            Native.Keep("series-x", "ps", "2560x1440", "quality", Xess.Value, "en", 50);
            Is(Ini.Get(Native.SettingsIni, "frame_generation") + Ini.Get(Native.SettingsIni, "frame_generator"), "2xxess", "native xess: writes 2x and xess");
            Is(Native.UsesXess(Ini.Get(Native.SettingsIni, "frame_generation")), true, "native xess: shown in list");
            Is(Native.UsesXess("off"), false, "native xess: off is not shown as xess");
            Is(Xess.Chosen, false, "native xess: does not turn on classic XeSS");
            // Leaving XeSS returns frame_generator to Native.Generator(rtx); classic XeSS stays untouched.
            Xess.Chosen = true;
            Native.Keep("series-x", "ps", "2560x1440", "quality", "3x", "en", 50);
            Is(Ini.Get(Native.SettingsIni, "frame_generation") + Ini.Get(Native.SettingsIni, "frame_generator"), "3xdlss", "native xess: leaving returns to dlss on RTX 50");
            Is(Xess.Chosen, true, "native xess: leaving does not turn off classic XeSS");
            Native.Keep("series-x", "ps", "2560x1440", "quality", Xess.Value, "en", 30);
            Native.Keep("series-x", "ps", "2560x1440", "quality", "off", "en", 30);
            Is(Ini.Get(Native.SettingsIni, "frame_generation") + Ini.Get(Native.SettingsIni, "frame_generator"), "offfsr", "native xess: leaving returns to fsr on RTX 30");
            // Player's own generator (fsr on RTX 50, dlss on RTX 30) is preserved when not using XeSS.
            Ini.Set(Native.SettingsIni, "picture", "frame_generator", "fsr");
            Native.Keep("series-x", "ps", "2560x1440", "quality", "2x", "en", 50);
            Is(Ini.Get(Native.SettingsIni, "frame_generator"), "fsr", "native xess: player's own fsr stays");
            Ini.Set(Native.SettingsIni, "picture", "frame_generator", "dlss");
            Native.Keep("series-x", "ps", "2560x1440", "quality", "2x", "en", 30);
            Is(Ini.Get(Native.SettingsIni, "frame_generator"), "dlss", "native xess: player's own dlss stays");
            // Chosen in Hustler's own menu: launcher recognises it even when classic XeSS is off.
            Xess.Chosen = false;
            Ini.Set(Native.SettingsIni, "picture", "frame_generation", "2x");
            Ini.Set(Native.SettingsIni, "picture", "frame_generator", "xess");
            Is(Native.UsesXess(Ini.Get(Native.SettingsIni, "frame_generation")) && !Xess.Chosen, true, "native xess: recognises in-game xess choice");
            Directory.Delete(xessDir, true);
            Is(Native.Env().ContainsKey("DARNER_XESS_PATH"), false, "native xess: path gone when files removed");
            string visix = Saves.Folder;
            Is(Native.Chosen, false, "native: Visix until it is chosen");
            Native.Chosen = true;
            Is(Native.Chosen && Saves.Folder == Native.Folder && Saves.Ours() == null, true, "native: chosen, with saves of its own");
            Native.Chosen = false;
            Is(!Native.Chosen && Saves.Folder == visix, true, "native: and back");
            Saves.Found ours = Saves.Visix();
            Is(ours != null, true, "native: Visix has saves here");
            Saves.Install(ours, Native.Data);
            Saves.Found there = Saves.In(Path.Combine(Native.Folder, "saves"));
            Is(there != null && there.Count == ours.Count && Saves.Ours().Count == ours.Count, true, "native: saves copied, Visix's stay");

            // Hustler F10 picture presets and console-look presets (Series X / Series S).
            Native.ApplyPicturePreset("low");
            Is(Native.ActivePicturePreset(), "low", "native preset: low active");
            Is(Ini.Get(Native.MenuIni, "console") + "|" + Ini.Get(Native.SettingsIni, "resolution") + "|" + Ini.Get(Native.SettingsIni, "upscaler_mode") + "|" + Ini.Get(Native.SettingsIni, "texture_detail") + "|" + Ini.Get(Native.MenuIni, "ray_tracing"),
                "series-s|1920x1080|performance|1 level down|off", "native preset: low writes expected values");
            Native.ApplyPicturePreset("max");
            Is(Native.ActivePicturePreset(), "max", "native preset: max active");
            Is(Ini.Get(Native.MenuIni, "console") + "|" + Ini.Get(Native.SettingsIni, "resolution") + "|" + Ini.Get(Native.SettingsIni, "upscaler_mode") + "|" + Ini.Get(Native.MenuIni, "ray_tracing"),
                "series-x|3840x2160|native|hardware", "native preset: max writes expected values");
            Native.ApplyConsolePreset("series-x");
            Is(Native.ActiveConsolePreset() + "|" + Native.ActivePicturePreset(), "series-x|custom", "native console preset: series-x active, picture_preset custom");
            Is(Ini.Get(Native.MenuIni, "console") + "|" + Ini.Get(Native.SettingsIni, "heat_haze") + "|" + Ini.Get(Native.SettingsIni, "upscaler_sharpening") + "|" + Ini.Get(Native.SettingsIni, "scaling_mode"),
                "series-x|off|0.2|1/1", "native console preset: series-x sets heat_haze off, sharpening 0.2, scaling 1/1");
            Native.ApplyConsolePreset("ps5-pro");
            Is(Native.ActiveConsolePreset() + "|" + Native.ActivePicturePreset(), "ps5-pro|custom", "native console preset: ps5-pro active");
            Is(Ini.Get(Native.MenuIni, "console") + "|" + Ini.Get(Native.MenuIni, "aniso") + "|" + Ini.Get(Native.SettingsIni, "ray_reconstruction") + "|" + Ini.Get(Native.SettingsIni, "rr_raw")
                + "|" + Ini.Get(Native.SettingsIni, "frame_rate") + "|" + Ini.Get(Native.SettingsIni, "global_illumination_quality") + "|" + Ini.Get(Native.SettingsIni, "bvh_quality")
                + "|" + Ini.Get(Native.SettingsIni, "shadow_soft_shadows") + "|" + Ini.Get(Native.SettingsIni, "weather"),
                "series-x|16|on|on|60|high|ultra|low|rain", "native console preset: ps5-pro writes expected values");
            Native.ApplyConsolePreset("series-s");
            Is(Native.ActiveConsolePreset() + "|" + Native.ActivePicturePreset(), "series-s|custom", "native console preset: series-s active after ps5-pro");
            Is(Ini.Get(Native.MenuIni, "console") + "|" + Ini.Get(Native.SettingsIni, "heat_haze") + "|" + Ini.Get(Native.SettingsIni, "upscaler_sharpening") + "|" + Ini.Get(Native.SettingsIni, "scaling_mode")
                + "|" + Ini.Get(Native.SettingsIni, "global_illumination_quality") + "|" + Ini.Get(Native.SettingsIni, "weather"),
                "series-s|off|0.2|1/1|default|rain", "native console preset: series-s resets ps5-pro overrides and keeps rain fix");
            Ini.Set(Native.SettingsIni, "picture", "scaling_mode", "2/3");
            Is(Native.ActiveConsolePreset(), "custom", "native console preset: changing scaling_mode back to 2/3 makes it custom");

            // DLSS 5 DLL installer / validator / remover.
            string fakeBad = Path.Combine(Paths.Root, "other.dll");
            File.WriteAllText(fakeBad, "not-a-dll");
            Is(Dlss5.Valid(fakeBad), false, "dlss5: wrong name rejected");
            string fakeNr = Path.Combine(Paths.Root, Dlss5.FileName);
            byte[] pe = new byte[1024 * 1024 + 16]; pe[0] = (byte)'M'; pe[1] = (byte)'Z';
            File.WriteAllBytes(fakeNr, pe);
            Is(Dlss5.Valid(fakeNr), true, "dlss5: valid MZ nvngx_dlssnr.dll accepted");
            Dlss5.Install(fakeNr);
            Is(Dlss5.Installed && File.Exists(Dlss5.Target), true, "dlss5: installed to bin\\dlss");
            Dlss5.Remove();
            Is(Dlss5.Installed, false, "dlss5: removed cleanly");
            File.Delete(fakeBad); File.Delete(fakeNr);
        }

        /// The detailed settings of Visix Hustler: its menu's own list, in files of its own.
        static void TestHustlerOptions()
        {
            string bad = "";
            var by = new Dictionary<string, Option>();
            Option.Rtx = 50; Option.VramMb = 8188;
            foreach (string code in Say.Codes)
                foreach (string console in new[] { "series-s", "series-x" })
                {
                    Say.Code = code; Option.Console = console;
                    int count = 0;
                    foreach (OptionTab tab in OptionTab.Read(true))
                    {
                        if (Say.Menu(tab.Name, true) == null) bad += code + ":" + tab.Name + " ";
                        foreach (KeyValuePair<string, List<Option>> section in tab.Sections)
                        {
                            if (Say.Menu(section.Key, true) == null) bad += code + ":" + section.Key + " ";
                            foreach (Option o in section.Value)
                            {
                                count++; by[o.Key] = o;
                                if (Say.Menu(o.Label, true) == null || Say.Menu(o.About, true) == null) bad += code + ":" + o.Key + " no text ";
                                List<Choice> all = o.Choices(50);
                                if (all.Count < 2) bad += code + ":" + o.Key + " one value ";
                                bool whose = false;
                                foreach (Choice c in all)
                                {
                                    if (c.Text.StartsWith("*") || c.Text.Contains("()") || c.Text.StartsWith("look.") || c.Text.StartsWith("menu.") || c.Text.Trim() == "" || c.Text.StartsWith(Say.Menu("menu.value.default"), StringComparison.OrdinalIgnoreCase)) bad += code + ":" + o.Key + "=" + c.Text + " ";
                                    if (c.Text.EndsWith(")")) whose = true;
                                    if (all.FindAll(delegate(Choice x) { return x.Text == c.Text; }).Count > 1) bad += code + ":" + o.Key + " twice " + c.Text + " ";
                                }
                                if (!whose && o.Key != "ambient_lighting_quality" && o.Key != "particle_lighting_quality" && o.Key != "hair_quality" && o.Key != "terrain_quality") bad += code + ":" + o.Key + " nobody's ";
                            }
                        }
                    }
                    if (count != by.Count) bad += code + " " + count + " of " + by.Count + " ";
                }
            Say.Code = "en"; Option.Console = "series-s";
            Console.WriteLine("      options of Visix Hustler " + by.Count);
            Is(bad, "", "native: every option has its texts, and each value says whose it is");
            Is(by.Count > 120, true, "native: its options are read");
            string visix = File.Exists(Paths.SettingsIni) ? File.ReadAllText(Paths.SettingsIni) : "", menu = File.ReadAllText(Paths.MenuIni);
            by["tree_quality"].Value = "high"; by["reflex"].Value = "boost"; by["fps_line"].Value = by["fps_line"].Values[1].Value; by["vibration_strength"].Value = "50";
            Is(Ini.Get(Native.SettingsIni, "tree_quality") + Ini.Get(Native.SettingsIni, "reflex") + Ini.Get(Native.MenuIni, "fps_line") + Ini.Get(Native.ControlsIni, "vibration_strength"),
                "highboost" + by["fps_line"].Values[1].Value + "50", "native: each option goes to its own file");
            Is((File.Exists(Paths.SettingsIni) ? File.ReadAllText(Paths.SettingsIni) : "") == visix && File.ReadAllText(Paths.MenuIni) == menu, true, "native: and none to Visix's");
            by["tree_quality"].Value = by["reflex"].Value = "default"; by["fps_line"].Value = by["fps_line"].Usual;
            Is(by["tree_quality"].Value == "default" && by["reflex"].Value == "default" && Ini.Get(Native.MenuIni, "fps_line") == null, true, "native: back to default");
            Is(by["dlss_preset"].Shown(new Machine()), false, "native: DLSS's model on RTX only");
            Is(Native.Env()["DARNER_WEATHER_FIX"] + Native.Env()["DARNER_DATA_DIR"], "1" + Native.Data, "native: what it is started with");
        }

        static int Main(string[] a)
        {
            string dir = Path.GetFullPath(a[0]);
            Is(Machine.Series("NVIDIA GeForce RTX 5070 Laptop GPU"), 50, "series 50 laptop");
            Is(Machine.Series("NVIDIA GeForce RTX 3060"), 30, "series 30");
            Is(Machine.Series("NVIDIA GeForce GTX 1660"), 0, "gtx is none");
            Is(Machine.Series("AMD Radeon RX 7800 XT"), 0, "amd is none");
            Is(Machine.StreamBudget(4096), 3000, "4 GB");
            Is(Machine.StreamBudget(6144), 4000, "6 GB");
            Is(Machine.StreamBudget(8188), 4500, "8 GB");
            Is(Machine.StreamBudget(12288), 7000, "12 GB");
            Is(Machine.LowRam(-1) || Machine.LowRam(9000), false, "ram: nothing said of enough, or of what is not known");
            Is(Machine.LowRam(5000), true, "ram: 5 GB free is little");
            Is(MainForm.ScreenSizeFor(5160, 2160) + "|" + MainForm.ScreenSizeFor(5120, 2160) + "|" + MainForm.ScreenSizeFor(1920, 1200) + "|" + MainForm.ScreenSizeFor(2560, 1600) + "|" + MainForm.ScreenSizeFor(1920, 1080) + "|" + MainForm.ScreenSizeFor(1366, 768),
                "5160x2160|5120x2160|1920x1200|2560x1600|1920x1080|1280x720", "screen size picks 5160x2160, 5120x2160, 1200p and 1600p");
            long free = Machine.FreeRamMb();
            Is(free > 0 && free <= Machine.Read().RamMb, true, "ram: what is free is read");
            Machine m = Machine.Read();
            Console.WriteLine("      this pc: " + m.Gpu + " " + m.VramMb + " MB, ram " + m.RamMb + " MB, avx2 " + m.Avx2);

            string ini = Path.Combine(dir, "t", "settings.ini");
            Ini.Set(ini, "picture", "resolution", "1920x1080");
            Is(Ini.Get(ini, "resolution"), "1920x1080", "ini made");
            File.WriteAllText(ini, "[picture]\n; about resolution = x\nresolution = default\nfps = 3\n[untested]\nwater = default\n");
            Ini.Set(ini, "picture", "resolution", "1280x720");
            Ini.Set(ini, "picture", "upscaler", "dlss");
            string[] l = File.ReadAllLines(ini);
            Is(string.Join("|", l), "[picture]|upscaler = dlss|; about resolution = x|resolution = 1280x720|fps = 3|[untested]|water = default", "ini kept in order");

            // The command line with a folder full of awkward signs.
            Paths.Root = Path.Combine(dir, "Çağrı & %PATH% (1) ^ ı!");
            Directory.CreateDirectory(Paths.Bin);
            Directory.CreateDirectory(Paths.Logs);
            File.Copy(a[1], Paths.Engine, true);
            string game = Path.Combine(dir, "Oyun & ş%TEMP%");
            string log = Path.Combine(Paths.Logs, "x.log");
            using (Process p = Process.Start(Engine.Command(game, "mnk", 4500, 40, log))) { p.WaitForExit(); Is(p.ExitCode, 7, "exit code comes through"); }
            string said = File.ReadAllText(log, Encoding.UTF8);
            Is(said.Contains("[run][" + Path.Combine(game, Paths.GameExe) + "][--stream-budget][4500][--execute]"), true, "arguments");
            Is(said.Contains("LARP_MOUSE_CAMERA=direct") && !said.Contains("LARP_CONTROLS="), true, "environment");
            Is(said.Contains("LARP_MFG_UNLOCKER=1"), true, "unlocker on for RTX 40");
            foreach (int rtx in new[] { 0, 20, 30, 50 })
                Is(Engine.Env(game, "auto", rtx).ContainsKey("LARP_MFG_UNLOCKER"), false, "unlocker not asked for on " + rtx);
            Is(Engine.Generator(50) + Engine.Generator(40) + Engine.Generator(30) + Engine.Generator(0), "skodarskodarfsrfsr", "generators");
            Directory.CreateDirectory(Engine.MfgFolder);
            foreach (string c in Say.Codes)
            {
                string bad = "";
                var en = Say.Texts("en"); var it = Say.Texts(c);
                foreach (string k in en.Keys)
                {
                    string v;
                    if (!it.TryGetValue(k, out v) || v.Trim() == "") { bad += k + " "; continue; }
                    foreach (string h in new[] { "{0}", "{1}", "{2}" }) if (en[k].Contains(h) != v.Contains(h)) bad += k + h + " ";
                    string.Format(v, 1, 2);
                }
                Is(bad + (it.Count - en.Count), "0", "texts of " + c);
            }
            Is(Say.Match("tr-TR") + Say.Match("pt-PT") + Say.Match("zh-Hant-HK") + Say.Match("zh-CN") + Say.Match("ja-JP"), "trpt-BRzh-TWzh-CNen", "language of Windows");
            Is(Say.S("write.failed").EndsWith(@"C:\Visix.") && Say.S("mfg.remove").Contains("\n\n"), true, "line ends and backslashes");
            int options = 0; string lost = "";
            var by = new Dictionary<string, Option>();
            foreach (string c in Say.Codes)
            {
                Say.Code = c;
                foreach (OptionTab tab in OptionTab.Read())
                {
                    if (Say.Menu(tab.Name) == null) lost += tab.Name + " ";
                    foreach (KeyValuePair<string, List<Option>> section in tab.Sections)
                    {
                        if (Say.Menu(section.Key) == null) lost += section.Key + " ";
                        foreach (Option o in section.Value)
                        {
                            options++; by[o.Key] = o;
                            if (Say.Menu(o.Label) == null || Say.Menu(o.About) == null || o.Choices(50).Count < 2) lost += c + ":" + o.Key + " ";
                        }
                    }
                }
            }
            Say.Code = "en";
            Console.WriteLine("      options " + by.Count);
            Is(lost, "", "every option has its texts");
            Is(by.Count > 90 && options == by.Count * Say.Codes.Length, true, "options read, each once");
            by["reflex"].Value = "boost"; by["tree_quality"].Value = "high";
            by["display_mode"].Value = "borderless"; by["sensitivity"].Value = "1.5";
            string env = File.Exists(Paths.EnvFile) ? File.ReadAllText(Paths.EnvFile) : null;
            Directory.CreateDirectory(Paths.Bin);
            File.WriteAllText(Paths.EnvFile, "# DLSS: M or K\nLARP_DLSS_PRESET=M\nLARP_UI_HALF=1\n");
            Option model = by["LARP_DLSS_PRESET"];
            Is(model.Value + string.Join("", model.Choices(50).ConvertAll(delegate(Choice c) { return c.Value; }).ToArray()), "MMKL", "DLSS's model is read from visix.env");
            model.Value = "K";
            Is(Engine.Env("", "auto", 50)["LARP_DLSS_PRESET"] + Engine.Env("", "auto", 50)["LARP_UI_HALF"] + File.ReadAllLines(Paths.EnvFile)[0], "K1# DLSS: M or K", "and written there, the rest as it was");
            model.Value = "J";
            Is(model.Choices(50).Exists(delegate(Choice c) { return c.Value == "J"; }), true, "a model of the player's own stays");
            Is(model.Shown(new Machine()).ToString() + Advice.For(new Machine { Gpu = "NVIDIA GeForce RTX 3060 Laptop GPU", VramMb = 6144 }, "1920x1080")["LARP_DLSS_PRESET"] + Advice.For(new Machine { Gpu = "NVIDIA GeForce RTX 5070 Laptop GPU", VramMb = 8188 }, "1920x1080")["LARP_DLSS_PRESET"], "FalseKM", "DLSS's model: RTX only, K advised for 20 and 30");
            var own = new Version(1, 0, 3, 0);
            Is(Updates.Read("{\"tag_name\": \"1.0.4\", \"name\": \"x\"}", own) + Updates.Read("{\"tag_name\":\"v1.0.10\"}", own), "1.0.41.0.10", "a newer version is news");
            Is(Updates.Read("{\"tag_name\":\"1.0.3\"}", own) == null && Updates.Read("{\"tag_name\":\"1.0.2\"}", own) == null && Updates.Read("<html>", own) == null, true, "the same, an older one or no answer is not");
            string page = Path.Combine(Paths.Root, "latest.json");
            Updates.Url = new Uri(page).AbsoluteUri;
            Updates.Look();
            Is(Updates.Newer == null, true, "no connection: no news");
            File.WriteAllText(page, "{\"tag_name\":\"99.0.0\"}");
            Updates.Look();
            Is(Updates.Newer + Updates.Told, "99.0.0False", "found and not told yet");
            Updates.Told = true;
            Is(Updates.Told, true, "told once");
            Is(Updates.First().ToString() + Updates.First(), "TrueFalse", "asked once in a run");
            Updates.Newer = null; File.Delete(page);
            Option tear = by["no_tearing"];
            Is(tear.Value, "0", "tearing is allowed as before");
            tear.Value = "1";
            Is(Ini.Get(Paths.MenuIni, "no_tearing"), "1", "no tearing goes to the menu's file");
            tear.Value = "0";
            Is(Ini.Get(Paths.MenuIni, "no_tearing") == null, true, "and is gone at default");
            Is(by["upscaler"].Choices(50).Find(delegate(Choice c) { return c.Value == "off"; }).Text.ToLowerInvariant().StartsWith(Say.Menu("menu.choice.upscaler_off").ToLowerInvariant()), true, "upscaler off is named the game's own");
            Is(Paths.Source == null, true, "not in a copy of the source");
            File.WriteAllText(Path.Combine(Paths.Root, ".larp-root"), "");
            Is(Paths.Source, Paths.Root, "in a copy of the source");
            File.Delete(Path.Combine(Paths.Root, ".larp-root"));
            Option hdr = by["LARP_HDR"], white = by["LARP_HDR_PAPER_WHITE"], most = by["LARP_HDR_MAX_NITS"];
            string before = File.ReadAllText(Paths.EnvFile);
            Is(hdr.Value + white.Value + most.Value, "0150", "HDR without its lines: off, 150, the screen's own");
            hdr.Value = "1"; white.Value = "200"; most.Value = "1000";
            Dictionary<string, string> with = Engine.Env("", "auto", 0);
            Is(with["LARP_HDR"] + " " + with["LARP_HDR_PAPER_WHITE"] + " " + with["LARP_HDR_MAX_NITS"] + hdr.Shown(new Machine()), "1 200 1000True", "HDR's lines reach the program, on any card");
            hdr.Value = "0"; white.Value = "150"; most.Value = "";
            Is(File.ReadAllText(Paths.EnvFile), before, "and are gone at default");
            if (env == null) File.Delete(Paths.EnvFile); else File.WriteAllText(Paths.EnvFile, env);
            Is(Ini.Get(Paths.SettingsIni, "reflex") + Ini.Get(Paths.SettingsIni, "tree_quality") + Ini.Get(Paths.MenuIni, "display_mode") + Ini.Get(Paths.ControlsIni, "sensitivity"),
                "boosthighborderless1.5", "each option goes to its own file");
            by["display_mode"].Value = "windowed"; by["reflex"].Value = "default";
            Is(Ini.Get(Paths.MenuIni, "display_mode") == null && by["display_mode"].Value == "windowed" && by["reflex"].Value == "default", true, "back to default");
            Is(by["upscaler"].Choices(0).Exists(delegate(Choice x) { return x.Value == "dlss"; }), false, "no DLSS without RTX");
            Is(by["frame_generator"].Choices(30).Exists(delegate(Choice x) { return x.Value == "skodar"; }), false, "no Skodar below RTX 40");
            by["stream_budget"].Value = "4000";
            Is(Engine.Command(game, "auto", 5000, 50, "x.log").Arguments.Contains("--stream-budget"), false, "a budget chosen in the menu is not overridden");
            by["stream_budget"].Value = "";
            Is(Engine.Command(game, "auto", 5000, 50, "x.log").Arguments.Contains("--stream-budget 5000"), true, "else the card's");
            File.Delete(Paths.ControlsIni);
            TestDefaults(by);
            TestMenu();
            TestSaves(dir);
            TestMods(game);
            TestCache(dir);
            TestPhotos(dir);
            TestSm86(game);
            TestNative(game, a[1]);
            TestHustlerOptions();
            string dll = Path.Combine(Engine.MfgFolder, "MFGUnlocker.dll");
            File.WriteAllText(dll, "");
            Is(Engine.Env(game, "auto", 30).ContainsKey("LARP_MFG_UNLOCKER") && Engine.Generator(30) == "dlss", true, "the player's own DLL is used on 30");
            Is(Engine.Env(game, "auto", 50).ContainsKey("LARP_MFG_UNLOCKER") || Engine.Generator(50) != "skodar", false, "and not on 50");
            File.Delete(dll);
            TestXemfg(game);
            Is(said.Contains("LARP_DATA_DIR=" + Paths.Data), true, "data folder");
            if (failed > 0) Console.WriteLine(said);

            if (a.Length > 2)
            {
                Nvidia.DlssBase = a[2] + "/rel/";
                Nvidia.StreamlineZip = a[2] + "/streamline.zip";
                Is(Nvidia.Missing().Count, 9, "all missing");
                int last = 0; bool back = false;
                Nvidia.Fetch(delegate(string w, int pct) { if (pct < last) back = true; last = pct; });
                Is(last, 100, "progress ends at 100"); Is(back, false, "progress never goes back");
                Is(Nvidia.Missing().Count, 0, "none missing");
                MfgUnlocker.Url = a[2] + "/mfg.zip";
                string no = "";
                try { MfgUnlocker.Fetch(delegate(string w, int pct) { }); } catch (Exception e) { no = e.Message; }
                Is(no.Contains("SHA256") && !Engine.External(30), true, "another unlocker zip is refused");
                MfgUnlocker.Size = long.Parse(a[3]); MfgUnlocker.Sha256 = a[4];
                MfgUnlocker.Fetch(delegate(string w, int pct) { });
                Is(Engine.External(30) && File.ReadAllText(dll) == "deneme", true, "the expected one is put in place");
                MfgUnlocker.Remove();
                Is(Engine.External(30), false, "and removed");
                // A wrong file must not be kept.
                File.Delete(Nvidia.All[0].Target);
                Nvidia.DlssBase = a[2] + "/bad/";
                string error = "";
                try { Nvidia.Fetch(delegate(string w, int pct) { }); } catch (Exception e) { error = e.Message; }
                Is(error.Contains("SHA256"), true, "a wrong file is refused");
                Is(File.Exists(Nvidia.All[0].Target), false, "and not kept");
            }
            Console.WriteLine(failed == 0 ? "all passed" : failed + " failed");
            return failed;
        }
    }
}

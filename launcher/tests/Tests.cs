// Run by launcher\build.ps1 -Test. With a base address, the downloads are
// taken from that server in place of NVIDIA's.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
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

        static int Main(string[] a)
        {
            string dir = Path.GetFullPath(a[0]);
            Is(Machine.Series("NVIDIA GeForce RTX 5070 Laptop GPU"), 50, "series 50 laptop");
            Is(Machine.Series("NVIDIA GeForce RTX 3060"), 30, "series 30");
            Is(Machine.Series("NVIDIA GeForce GTX 1660"), 0, "gtx is none");
            Is(Machine.Series("AMD Radeon RX 7800 XT"), 0, "amd is none");
            Is(Machine.StreamBudget(6144), 3000, "6 GB");
            Is(Machine.StreamBudget(8188), 4500, "8 GB");
            Is(Machine.StreamBudget(12288), 7000, "12 GB");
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
            using (Process p = Process.Start(Engine.Command(game, "series-x", "mnk", 4500, 40, log))) { p.WaitForExit(); Is(p.ExitCode, 7, "exit code comes through"); }
            string said = File.ReadAllText(log, Encoding.UTF8);
            Is(said.Contains("[run][" + Path.Combine(game, Paths.GameExe) + "][--console][series-x][--stream-budget][4500][--execute]"), true, "arguments");
            Is(said.Contains("LARP_CONTROLS=mnk"), true, "environment");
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
            Is(Ini.Get(Paths.SettingsIni, "reflex") + Ini.Get(Paths.SettingsIni, "tree_quality") + Ini.Get(Paths.MenuIni, "display_mode") + Ini.Get(Paths.ControlsIni, "sensitivity"),
                "boosthighborderless1.5", "each option goes to its own file");
            by["display_mode"].Value = "windowed"; by["reflex"].Value = "default";
            Is(Ini.Get(Paths.MenuIni, "display_mode") == null && by["display_mode"].Value == "windowed" && by["reflex"].Value == "default", true, "back to default");
            Is(by["upscaler"].Choices(0).Exists(delegate(Choice x) { return x.Value == "dlss"; }), false, "no DLSS without RTX");
            Is(by["frame_generator"].Choices(30).Exists(delegate(Choice x) { return x.Value == "skodar"; }), false, "no Skodar below RTX 40");
            by["stream_budget"].Value = "4000";
            Is(Engine.Command(game, "series-x", "auto", 5000, 50, "x.log").Arguments.Contains("--stream-budget"), false, "a budget chosen in the menu is not overridden");
            by["stream_budget"].Value = "";
            Is(Engine.Command(game, "series-x", "auto", 5000, 50, "x.log").Arguments.Contains("--stream-budget 5000"), true, "else the card's");
            File.Delete(Paths.ControlsIni);
            string dll = Path.Combine(Engine.MfgFolder, "MFGUnlocker.dll");
            File.WriteAllText(dll, "");
            Is(Engine.Env(game, "auto", 30).ContainsKey("LARP_MFG_UNLOCKER") && Engine.Generator(30) == "dlss", true, "the player's own DLL is used on 30");
            Is(Engine.Env(game, "auto", 50).ContainsKey("LARP_MFG_UNLOCKER") || Engine.Generator(50) != "skodar", false, "and not on 50");
            File.Delete(dll);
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

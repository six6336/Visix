// Stands in for larp.exe and darner.exe in the tests: says its arguments and variables.
using System;
using System.Collections;
using System.Text;

static class Echo
{
    static int Main(string[] a)
    {
        Console.OutputEncoding = new UTF8Encoding(false);
        Console.WriteLine("[" + string.Join("][", a) + "]");
        foreach (DictionaryEntry e in Environment.GetEnvironmentVariables())
            if (((string)e.Key).StartsWith("LARP_") || ((string)e.Key).StartsWith("DARNER_")) Console.WriteLine(e.Key + "=" + e.Value);
        return 7;
    }
}

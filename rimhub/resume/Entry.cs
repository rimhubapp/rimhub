using System.Security.Cryptography;
using System.Text;
using Verse;

namespace RimHubResume;

[StaticConstructorOnStartup]
public static class Entry
{
    const string Prefix = "-rimhub-resume=";

    static Entry()
    {
        var args = Environment.GetCommandLineArgs().Where(a => a.StartsWith(Prefix, StringComparison.Ordinal)).ToArray();
        if (args.Length != 1) return;
        var token = args[0][Prefix.Length..];
        if (token.Length != 128 || !token.All(Uri.IsHexDigit)) return;
        LongEventHandler.ExecuteWhenFinished(() => TryLoad(token));
    }

    static void TryLoad(string token)
    {
        if (Current.ProgramState != ProgramState.Entry) return;
        try
        {
            var file = new DirectoryInfo(GenFilePaths.SavedGamesFolderPath).EnumerateFiles("*.rws").SingleOrDefault(f =>
                Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(f.Name))) == token[..64]);
            if (file == null || file.Attributes.HasFlag(FileAttributes.ReparsePoint))
                throw new IOException();
            using var stream = file.OpenRead();
            if (Convert.ToHexString(SHA256.HashData(stream)) != token[64..])
                throw new IOException();
            GameDataSaveLoader.LoadGame(Path.GetFileNameWithoutExtension(file.Name));
        }
        catch (Exception)
        {
            Log.Warning("RimHub Resume could not verify or load the requested save. Select it from Load Game.");
        }
    }
}


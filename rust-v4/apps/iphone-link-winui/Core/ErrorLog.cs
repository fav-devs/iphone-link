namespace IPhoneLink.Core;

/// <summary>
/// The app's own errors (unhandled .NET exceptions) in
/// %LOCALAPPDATA%\iPhoneLink\logs\winui-errors.log, beside the engine's
/// winui.log. The Windows user name is masked; the file stays under 1 MB.
/// </summary>
public static class ErrorLog
{
    private static readonly object Gate = new();

    public static string Folder => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "iPhoneLink", "logs");

    public static void Write(string kind, object? error)
    {
        try
        {
            string text = $"{DateTime.Now:yyyy-MM-dd HH:mm:ss} [{kind}] {error}";
            string user = Environment.UserName;
            if (user.Length > 1)
            {
                text = text.Replace(user, "<user>", StringComparison.OrdinalIgnoreCase);
            }
            lock (Gate)
            {
                Directory.CreateDirectory(Folder);
                string path = Path.Combine(Folder, "winui-errors.log");
                if (File.Exists(path) && new FileInfo(path).Length > 1024 * 1024)
                {
                    File.Move(path, Path.ChangeExtension(path, ".old"), true);
                }
                File.AppendAllText(path, text + Environment.NewLine);
            }
        }
        catch
        {
            // Logging must never take the app down.
        }
    }
}

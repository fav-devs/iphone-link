using System.Text.Json.Nodes;
using Windows.ApplicationModel.DataTransfer;

namespace IPhoneLink.Core;

/// <summary>
/// What the toolbar, the dock, the menus and the Alt shortcuts do. Each
/// shows its result through the engine's notices.
/// </summary>
public static class Actions
{
    private static Engine E => Engine.Shared;

    public static void Press(string button) => E.Fire(new { cmd = "button", name = button });

    public static void CopyText() => E.Fire(new { cmd = "copy_text" });

    public static void GrabLink() => E.Fire(new { cmd = "grab_link" });

    public static void Screenshot() => E.Fire(new { cmd = "screenshot" });

    public static async Task ToggleRecordAsync()
    {
        var r = await E.RunAsync(new { cmd = "record" });
        if (r["ok"]?.GetValue<bool>() == false)
        {
            App.Window?.ShowNotice(new Notice(r["error"]?.ToString() ?? "Recording failed.", true, false));
        }
    }

    /// <summary>Types this PC's clipboard text on the iPhone.</summary>
    public static async Task PasteClipboardAsync()
    {
        string text = "";
        try
        {
            var view = Clipboard.GetContent();
            if (view.Contains(StandardDataFormats.Text))
            {
                text = await view.GetTextAsync();
            }
        }
        catch (Exception)
        {
            // The clipboard is busy; the engine says so below.
        }
        var r = await E.RunAsync(new { cmd = "paste", text });
        if (r["ok"]?.GetValue<bool>() == false)
        {
            App.Window?.ShowNotice(new Notice(r["error"]?.ToString() ?? "Paste failed.", true, false));
        }
    }

    /// <summary>Portrait and landscape (Alt+L in the Slint app turns it).</summary>
    public static void Rotate(bool cycle = false) => E.Fire(new { cmd = "rotate", how = cycle ? "cycle" : "toggle" });

    public static async Task ToggleStealthAsync() => Report(await E.ApiAsync("POST", "/api/device/stealth", new { }));

    public static async Task LockAsync() => Report(await E.ApiAsync("POST", "/api/device/lock", new { }));

    /// <summary>Wakes the iPhone and types the saved passcode, if there is one.</summary>
    public static async Task WakeUnlockAsync() => Report(await E.ApiAsync("POST", "/api/device/wake-unlock", new { }));

    public static async Task ToggleKeyboardAsync() =>
        Report(await E.ApiAsync("POST", "/api/keyboard/toggle-onscreen", new { }));

    public static async Task ClearCopyCacheAsync() =>
        Report(await E.ApiAsync("POST", "/api/keyboard/shortcut", new { action = "clear-copy-cache" }));

    /// <summary>Mutes or unmutes the iPhone's sound on this PC.</summary>
    public static async Task ToggleMuteAsync()
    {
        bool muted = E.Settings["audioMuted"]?.GetValue<bool>() ?? false;
        await E.SetAsync(new { audioMuted = !muted });
        await E.ApiAsync("POST", "/api/audio", new { muted = !muted });
        App.Window?.ShowNotice(new Notice(muted ? "Sound on." : "Sound muted.", false, false));
    }

    public static void Stop() => E.Fire(new { cmd = "stop" });

    /// <summary>The engine's Alt shortcuts, from the keyboard on the stage.</summary>
    public static void RunShortcut(string action)
    {
        _ = action switch
        {
            "toggle_keyboard" => ToggleKeyboardAsync(),
            "copy_text" => Run(CopyText),
            "paste" => PasteClipboardAsync(),
            "grab_link" => Run(GrabLink),
            "clear_cache" => ClearCopyCacheAsync(),
            "toggle_landscape" => Run(() => Rotate()),
            "toggle_stealth" => ToggleStealthAsync(),
            "lock" => LockAsync(),
            "wake_unlock" => WakeUnlockAsync(),
            "toggle_mute" => ToggleMuteAsync(),
            "swipe_back" => Run(() => Press("back")),
            _ => Task.CompletedTask,
        };
    }

    private static Task Run(Action a)
    {
        a();
        return Task.CompletedTask;
    }

    /// <summary>Shows an API answer's message, if it has one.</summary>
    public static void Report(JsonNode? body)
    {
        if (body is not JsonObject o)
        {
            return;
        }
        bool ok = o["ok"] is JsonValue v && v.TryGetValue(out bool b) ? b : true;
        string msg = o.Str("message_en");
        if (msg.Length == 0)
        {
            msg = o.Str("message");
        }
        if (msg.Length == 0 && !ok)
        {
            msg = o.Str("error");
        }
        if (msg.Length > 0)
        {
            App.Window?.ShowNotice(new Notice(msg, !ok, false));
        }
    }
}

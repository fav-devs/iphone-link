using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Dispatching;

namespace IPhoneLink.Core;

/// <summary>
/// The Rust engine: commands in, events out on the UI thread. One per app.
/// </summary>
public sealed class Engine
{
    public static Engine Shared { get; } = new();

    private DispatcherQueue? _queue;
    private bool _started;

    /// <summary>The last of each event, for pages that open later.</summary>
    public MirrorState State { get; private set; } = MirrorState.Idle;
    public VideoInfo Video { get; private set; } = VideoInfo.None;
    public IReadOnlyList<DeviceCard> Devices { get; private set; } = [];
    public string SelectedUdid { get; private set; } = "";
    public StatusInfo Status { get; private set; } = StatusInfo.None;
    public JsonObject Settings { get; private set; } = new();

    public event Action<MirrorState>? StateChanged;
    public event Action<VideoInfo>? VideoChanged;
    public event Action<IReadOnlyList<DeviceCard>>? DevicesChanged;
    public event Action<StatusInfo>? StatusChanged;
    public event Action<JsonObject>? SettingsChanged;
    public event Action<Notice>? NoticeRaised;
    public event Action<StartDecision>? DecisionNeeded;
    public event Action<string>? ShortcutPressed;

    private Engine() { }

    public unsafe void Start(DispatcherQueue queue)
    {
        if (_started)
        {
            return;
        }
        _started = true;
        _queue = queue;
        Native.Start(0, &OnEvent);
    }

    [UnmanagedCallersOnly(CallConvs = new[] { typeof(CallConvCdecl) })]
    private static unsafe void OnEvent(nint ctx, byte* json)
    {
        string? text = Marshal.PtrToStringUTF8((nint)json);
        if (text is null)
        {
            return;
        }
        Shared._queue?.TryEnqueue(() => Shared.Dispatch(text));
    }

    private void Dispatch(string text)
    {
        JsonNode? node;
        try
        {
            node = JsonNode.Parse(text);
        }
        catch (JsonException)
        {
            return;
        }
        if (node is not JsonObject o)
        {
            return;
        }
        switch (o.Str("type"))
        {
            case "state":
                State = MirrorState.From(o);
                StateChanged?.Invoke(State);
                break;
            case "video":
                Video = VideoInfo.From(o);
                VideoChanged?.Invoke(Video);
                break;
            case "devices":
                SelectedUdid = o.Str("selected_udid");
                Devices = (o["devices"] as JsonArray ?? new JsonArray())
                    .OfType<JsonObject>()
                    .Select(DeviceCard.From)
                    .ToList();
                DevicesChanged?.Invoke(Devices);
                break;
            case "status":
                Status = StatusInfo.From(o);
                StatusChanged?.Invoke(Status);
                break;
            case "settings":
                Settings = o;
                SettingsChanged?.Invoke(o);
                break;
            case "notice":
                NoticeRaised?.Invoke(new Notice(o.Str("text"), o.Bool("error"), o.Bool("busy")));
                break;
            case "decision":
                DecisionNeeded?.Invoke(new StartDecision(
                    o.Str("reason"), o.Str("message"), o.Str("udid"), o.Str("transport")));
                break;
            case "shortcut":
                ShortcutPressed?.Invoke(o.Str("action"));
                break;
        }
    }

    // ----- commands -----

    /// <summary>Runs a command on the calling thread (quick ones only).</summary>
    public JsonObject Run(object command)
    {
        string answer = Native.RunCommand(JsonSerializer.Serialize(command));
        return JsonNode.Parse(answer) as JsonObject ?? new JsonObject { ["ok"] = false };
    }

    /// <summary>Runs a command off the UI thread.</summary>
    public Task<JsonObject> RunAsync(object command) => Task.Run(() => Run(command));

    /// <summary>One request to the Windows app's API; returns its JSON body.</summary>
    public async Task<JsonNode?> ApiAsync(string method, string path, object? body = null)
    {
        var answer = await RunAsync(new { cmd = "api", method, path, body = body ?? new { } });
        return answer["body"];
    }

    public Task<JsonObject> SetAsync(object patch) => RunAsync(new { cmd = "set", patch });

    public void Fire(object command) => _ = RunAsync(command);

    public static void Pointer(int kind, double nx, double ny) => Native.Pointer(kind, (float)nx, (float)ny);

    public static void Wheel(double nx, double ny, int dx, int dy, bool ctrl) =>
        Native.Wheel((float)nx, (float)ny, dx, dy, ctrl);

    public static void Key(bool down, ushort vk, bool ctrl, bool alt, bool shift, bool repeat) =>
        Native.Key(down ? 0 : 1, vk, ctrl, alt, shift, repeat);

    public static void Char(uint codepoint, bool ctrl, bool alt) => Native.Char(codepoint, ctrl, alt);

    public void Shutdown()
    {
        if (_started)
        {
            Run(new { cmd = "shutdown" });
        }
    }
}

internal static class JsonExt
{
    public static string Str(this JsonObject o, string key) =>
        o[key] is JsonValue v && v.TryGetValue(out string? s) ? s ?? "" : "";

    public static bool Bool(this JsonObject o, string key) =>
        o[key] is JsonValue v && v.TryGetValue(out bool b) && b;

    public static double Num(this JsonObject o, string key, double fallback = 0) =>
        o[key] is JsonValue v && v.TryGetValue(out double d) ? d : fallback;

    public static JsonObject Obj(this JsonObject o, string key) => o[key] as JsonObject ?? new JsonObject();
}

using System.Text.Json.Nodes;

namespace IPhoneLink.Core;

public enum Phase { Idle, Connecting, Streaming, Error }

/// <summary>The engine's "state" event: where mirroring is.</summary>
public sealed record MirrorState(
    Phase Phase,
    string Stage,
    string Detail,
    string Error,
    string Transport,
    bool AirPlay,
    bool Reconnecting,
    double Fps,
    string ScreenPhase)
{
    public static readonly MirrorState Idle = new(Phase.Idle, "", "", "", "", false, false, 0, "idle");

    public static MirrorState From(JsonObject o) => new(
        o.Str("phase") switch
        {
            "connecting" => Phase.Connecting,
            "streaming" => Phase.Streaming,
            "error" => Phase.Error,
            _ => Phase.Idle,
        },
        o.Str("stage"),
        o.Str("detail"),
        o.Str("error"),
        o.Str("transport"),
        o.Bool("airplay"),
        o.Bool("reconnecting"),
        o.Num("fps"),
        o.Str("screen_phase"));

    public bool IsActive => Phase is Phase.Connecting or Phase.Streaming;

    /// <summary>Waiting for the iPhone to start AirPlay mirroring.</summary>
    public bool WaitingForAirPlay => Stage == "waiting_airplay";

    /// <summary>The connect steps (Pair, Prepare, Start video), 1-based, as the Slint app.</summary>
    public int ConnectStep =>
        Stage is "downloading_ddi" or "mounting_ddi" ? 2
        : ScreenPhase == "running" || Stage == "waiting_frame" ? 3
        : 1;
}

/// <summary>The engine's "video" event: the picture as shown.</summary>
public sealed record VideoInfo(int Width, int Height, int Rotation, bool HasFrame, string Codec)
{
    public static readonly VideoInfo None = new(0, 0, 0, false, "");

    public static VideoInfo From(JsonObject o) => new(
        (int)o.Num("width"), (int)o.Num("height"), (int)o.Num("rotation"), o.Bool("has_frame"), o.Str("codec"));

    /// <summary>Width over height; an iPhone's shape until the first frame.</summary>
    public double Aspect => Width > 16 && Height > 16 ? (double)Width / Height : 1179.0 / 2556.0;

    public bool Landscape => Width > Height;
}

/// <summary>One iPhone on the launch screen.</summary>
public sealed record DeviceCard(
    string Udid, string Name, string Model, string Title, string Line, string Badge,
    bool Usb, bool Wifi, string Ip, bool Online, bool Selected)
{
    public static DeviceCard From(JsonObject o) => new(
        o.Str("udid"), o.Str("name"), o.Str("model"), o.Str("title"), o.Str("line"), o.Str("badge"),
        o.Bool("usb"), o.Bool("wifi"), o.Str("ip"), o.Bool("online"), o.Bool("selected"));

    public string Glyph => Model.Contains("iPad", StringComparison.OrdinalIgnoreCase) ? "\uE70A" : "\uE8EA";
}

/// <summary>The engine's "status" event: recording, sound, the dimmed screen.</summary>
public sealed record StatusInfo(bool Recording, bool RecordingWaiting, string RecordingLabel, bool Stealth, bool PcAudio, bool Server)
{
    public static readonly StatusInfo None = new(false, false, "", false, false, false);

    public static StatusInfo From(JsonObject o)
    {
        var rec = o.Obj("recording");
        var audio = o.Obj("audio");
        return new(rec.Bool("active"), rec.Bool("waiting"), rec.Str("label"), o.Bool("stealth"),
            audio.Bool("pc_active"), o.Bool("server"));
    }
}

public sealed record Notice(string Text, bool Error, bool Busy);

/// <summary>The start needs the user's choice (e.g. AirPlay on an older iOS).</summary>
public sealed record StartDecision(string Reason, string Message, string Udid, string Transport);

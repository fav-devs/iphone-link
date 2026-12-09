using System.Text;
using System.Text.Json.Nodes;
using IPhoneLink.Core;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Navigation;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace IPhoneLink.Views;

/// <summary>Settings: the Slint app's settings and Developer page, as Fluent cards.</summary>
public sealed partial class SettingsPage : Page
{
    private static Engine E => Engine.Shared;

    private bool _loading = true;
    private readonly DispatcherTimer _cropTimer = new() { Interval = TimeSpan.FromMilliseconds(250) };
    private readonly DispatcherTimer _volumeTimer = new() { Interval = TimeSpan.FromMilliseconds(200) };
    private readonly DispatcherTimer _speedTimer = new() { Interval = TimeSpan.FromMilliseconds(250) };
    private readonly DispatcherTimer _logTimer = new() { Interval = TimeSpan.FromMilliseconds(700) };
    private ulong _logSeq;
    private readonly LinkedList<string> _logLines = new();
    private string _releaseUrl = "";

    public SettingsPage()
    {
        InitializeComponent();
        _cropTimer.Tick += async (_, _) =>
        {
            _cropTimer.Stop();
            await E.SetAsync(new
            {
                crop = new
                {
                    top = (int)CropTop.Value,
                    bottom = (int)CropBottom.Value,
                    left = (int)CropLeft.Value,
                    right = (int)CropRight.Value,
                },
            });
        };
        _volumeTimer.Tick += async (_, _) =>
        {
            _volumeTimer.Stop();
            int v = (int)VolumeSlider.Value;
            await E.SetAsync(new { audioVolume = v, pcVolume = v });
            await E.ApiAsync("POST", "/api/audio", new { volume = v });
        };
        _speedTimer.Tick += async (_, _) =>
        {
            _speedTimer.Stop();
            await E.SetAsync(new { trackpadSpeed = (int)SpeedSlider.Value });
        };
        _logTimer.Tick += (_, _) => PollLogs();
    }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        E.SettingsChanged += Load;
        Load(E.Settings);
        LoadDev();
    }

    protected override void OnNavigatedFrom(NavigationEventArgs e)
    {
        base.OnNavigatedFrom(e);
        E.SettingsChanged -= Load;
        _logTimer.Stop();
    }

    // ----- reading the settings into the cards -----

    private static void Select(ComboBox box, string tag)
    {
        foreach (var item in box.Items.OfType<ComboBoxItem>())
        {
            if ((item.Tag as string) == tag)
            {
                box.SelectedItem = item;
                return;
            }
        }
        box.SelectedIndex = 0;
    }

    private static string TagOf(ComboBox box) => (box.SelectedItem as ComboBoxItem)?.Tag as string ?? "";

    private void Load(JsonObject s)
    {
        _loading = true;
        Select(ThemeBox, s.Str("theme") == "light" ? "light" : "dark");
        Select(ProfileBox, s.Str("deviceProfile"));
        AutoRotateSwitch.IsOn = s.Bool("autoRotate");
        ImmersiveSwitch.IsOn = s.Bool("immersiveMirroring");
        ZoomSwitch.IsOn = s.Bool("zoomToFill");
        var crop = s.Obj("crop");
        CropTop.Value = crop.Num("top");
        CropBottom.Value = crop.Num("bottom");
        CropLeft.Value = crop.Num("left");
        CropRight.Value = crop.Num("right");

        string audioOut = s.Str("audioOut");
        Select(AudioOutBox, audioOut is "device" or "bluetooth" ? audioOut : "pc");
        MuteToggle.IsChecked = s.Bool("audioMuted");
        VolumeSlider.Value = s.Num("audioVolume", 100);
        Select(BufferBox, s.Str("audioBufferPreset") is var b && b.Length > 0 ? b : "normal");
        LipSyncSwitch.IsOn = s.Bool("lipSync");

        SpeedSlider.Value = s.Num("trackpadSpeed", 100);
        CrossSwitch.IsOn = s.Bool("crossPlatformShortcuts");
        CtrlVSwitch.IsOn = s.Bool("ctrlVPastesPc");

        PinState.Text = s.Bool("hasUnlockPin") ? "Saved" : "Not set";

        AutoUpdateSwitch.IsOn = s.Bool("autoCheckUpdate");
        Select(ChannelBox, s.Str("updateChannel") == "beta" ? "beta" : "stable");
        string version = s.Str("engineVersion");
        VersionRun.Text = version.Length > 0 ? $"iPhone Link v{version}" : "iPhone Link";
        AboutExpander.Description = "WinUI 3 app on the Windows app's Rust engine.";
        _loading = false;
    }

    private void LoadDev()
    {
        var r = E.Run(new { cmd = "dev_state" });
        var prefs = r.Obj("prefs");
        _loading = true;
        Select(TiltBox, prefs.Str("tiltMode"));
        AutoDimSwitch.IsOn = prefs.Bool("autoDim");
        RemoteSwitch.IsOn = prefs.Bool("remoteMcp");
        LogsSwitch.IsOn = r.Bool("logs");
        _loading = false;
        AgentText.Text = r.Str("agent");
        if (LogsSwitch.IsOn)
        {
            _logTimer.Start();
        }
    }

    private async Task Set(object patch)
    {
        if (!_loading)
        {
            await E.SetAsync(patch);
        }
    }

    // ----- Display -----

    private async void OnTheme(object sender, SelectionChangedEventArgs e) => await Set(new { theme = TagOf(ThemeBox) });

    private async void OnProfile(object sender, SelectionChangedEventArgs e)
    {
        if (_loading)
        {
            return;
        }
        Actions.Report(await E.ApiAsync("POST", "/api/settings/device-profile", new { deviceProfile = TagOf(ProfileBox) }));
        E.Fire(new { cmd = "settings" });
    }

    private async void OnAutoRotate(object sender, RoutedEventArgs e) => await Set(new { autoRotate = AutoRotateSwitch.IsOn });

    private async void OnImmersive(object sender, RoutedEventArgs e) => await Set(new { immersiveMirroring = ImmersiveSwitch.IsOn });

    private async void OnZoom(object sender, RoutedEventArgs e) => await Set(new { zoomToFill = ZoomSwitch.IsOn });

    private void OnTilt(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading)
        {
            E.Run(new { cmd = "tilt_mode", mode = TagOf(TiltBox) });
        }
    }

    private void OnRecenter(object sender, RoutedEventArgs e) => E.Fire(new { cmd = "tilt_recenter" });

    private void OnCrop(object sender, RangeBaseValueChangedEventArgs e)
    {
        if (!_loading)
        {
            _cropTimer.Stop();
            _cropTimer.Start();
        }
    }

    private void OnCropReset(object sender, RoutedEventArgs e)
    {
        CropTop.Value = CropBottom.Value = CropLeft.Value = CropRight.Value = 0;
    }

    // ----- Sound -----

    private async void OnAudioOut(object sender, SelectionChangedEventArgs e)
    {
        if (_loading)
        {
            return;
        }
        string target = TagOf(AudioOutBox);
        await E.SetAsync(new { audioOut = target });
        Actions.Report(await E.ApiAsync("POST", "/api/audio", new { audioOut = target }));
    }

    private async void OnMute(object sender, RoutedEventArgs e)
    {
        bool muted = MuteToggle.IsChecked == true;
        await E.SetAsync(new { audioMuted = muted });
        await E.ApiAsync("POST", "/api/audio", new { muted });
    }

    private void OnVolume(object sender, RangeBaseValueChangedEventArgs e)
    {
        if (!_loading)
        {
            _volumeTimer.Stop();
            _volumeTimer.Start();
        }
    }

    private async void OnBuffer(object sender, SelectionChangedEventArgs e) => await Set(new { audioBufferPreset = TagOf(BufferBox) });

    private async void OnLipSync(object sender, RoutedEventArgs e) => await Set(new { lipSync = LipSyncSwitch.IsOn });

    private async void OnStartAudio(object sender, RoutedEventArgs e) =>
        Actions.Report(await E.ApiAsync("POST", "/api/audio", new { audioOut = "pc", muted = false, forceStream = true }));

    // ----- Keyboard and mouse -----

    private void OnSpeed(object sender, RangeBaseValueChangedEventArgs e)
    {
        if (!_loading)
        {
            _speedTimer.Stop();
            _speedTimer.Start();
        }
    }

    private async void OnCross(object sender, RoutedEventArgs e) => await Set(new { crossPlatformShortcuts = CrossSwitch.IsOn });

    private async void OnCtrlV(object sender, RoutedEventArgs e) => await Set(new { ctrlVPastesPc = CtrlVSwitch.IsOn });

    // ----- iPhone -----

    private void OnAutoDim(object sender, RoutedEventArgs e)
    {
        if (!_loading)
        {
            E.Run(new { cmd = "auto_dim", on = AutoDimSwitch.IsOn });
        }
    }

    private async void OnPinSave(object sender, RoutedEventArgs e)
    {
        string pin = PinBox.Password.Trim();
        if (pin.Length is not (4 or 6) || !pin.All(char.IsAsciiDigit))
        {
            App.Window?.ShowNotice(new Notice("The passcode is 4 or 6 digits.", true, false));
            return;
        }
        await E.SetAsync(new { unlockPin = pin });
        PinBox.Password = "";
        App.Window?.ShowNotice(new Notice("Passcode saved.", false, false));
    }

    private async void OnPinRemove(object sender, RoutedEventArgs e)
    {
        await E.SetAsync(new { unlockPin = "" });
        PinBox.Password = "";
        App.Window?.ShowNotice(new Notice("Passcode removed.", false, false));
    }

    private async void OnDeveloperMode(object sender, RoutedEventArgs e)
    {
        App.Window?.ShowNotice(new Notice("Asking the iPhone...", false, true));
        Actions.Report(await E.ApiAsync("POST", "/api/device/unlock-developer-mode", new { }));
    }

    private async void OnWipe(object sender, RoutedEventArgs e)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            Title = "Clear copied text?",
            Content = "The text and pictures kept for Copy text and Copy link are deleted.",
            PrimaryButtonText = "Clear",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Close,
        };
        if (await dialog.ShowAsync() == ContentDialogResult.Primary)
        {
            Actions.Report(await E.ApiAsync("POST", "/api/device/wipe-privacy-data", new { }));
            App.Window?.ShowNotice(new Notice("Cleared.", false, false));
        }
    }

    // ----- Connection -----

    private async void OnDiagnostics(object sender, RoutedEventArgs e)
    {
        App.Window?.ShowNotice(new Notice("Checking...", false, true));
        var body = await E.ApiAsync("POST", "/api/driver/diagnostics", new { });
        App.Window?.ShowNotice(new Notice("", false, false));
        string report = body is JsonObject o
            ? (o.Str("report") is var r && r.Length > 0 ? r : (o["diagnostics"]?.ToJsonString(new() { WriteIndented = true }) ?? o.ToJsonString()))
            : body?.ToString() ?? "No answer.";
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            Title = "Connection check",
            Content = new ScrollViewer
            {
                MaxHeight = 420,
                Content = new TextBlock { Text = report, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true, FontSize = 12 },
            },
            PrimaryButtonText = "Copy",
            CloseButtonText = "Close",
        };
        if (await dialog.ShowAsync() == ContentDialogResult.Primary)
        {
            CopyToClipboard(report);
        }
    }

    private async void OnRepair(object sender, RoutedEventArgs e)
    {
        App.Window?.ShowNotice(new Notice("Repairing the Apple driver...", false, true));
        Actions.Report(await E.ApiAsync("POST", "/api/driver/repair", new { }));
    }

    private async void OnHevc(object sender, RoutedEventArgs e) =>
        Actions.Report(await E.ApiAsync("POST", "/api/system/install_hevc", new { }));

    // ----- Developer -----

    private static void CopyToClipboard(string text)
    {
        var data = new DataPackage();
        data.SetText(text);
        Clipboard.SetContent(data);
    }

    private void OnCopyMcp(object sender, RoutedEventArgs e)
    {
        var r = E.Run(new { cmd = "mcp_setup" });
        CopyToClipboard(r.Str("text"));
        App.Window?.ShowNotice(new Notice(r.Bool("remote")
            ? "Copied the Tailscale setup (it contains the access token: keep it private)."
            : $"Copied: {r.Str("text")}", false, false));
    }

    private void OnRemote(object sender, RoutedEventArgs e)
    {
        if (_loading)
        {
            return;
        }
        var r = E.Run(new { cmd = "remote_mcp", on = RemoteSwitch.IsOn });
        App.Window?.ShowNotice(new Notice(r.Str("message"), false, false));
        LoadDev();
    }

    private void OnNewToken(object sender, RoutedEventArgs e)
    {
        var r = E.Run(new { cmd = "new_mcp_token" });
        App.Window?.ShowNotice(new Notice(r.Str("message"), false, false));
    }

    private void OnStartWda(object sender, RoutedEventArgs e) => E.Fire(new { cmd = "start_wda" });

    private void OnDeviceRotateLeft(object sender, RoutedEventArgs e) => E.Fire(new { cmd = "device_rotate", direction = "left" });

    private void OnDeviceRotateRight(object sender, RoutedEventArgs e) => E.Fire(new { cmd = "device_rotate", direction = "right" });

    private void OnSetLocation(object sender, RoutedEventArgs e)
    {
        var parts = LocationBox.Text.Split(',', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries);
        if (parts.Length == 2
            && double.TryParse(parts[0], System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out double lat)
            && double.TryParse(parts[1], System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out double lon))
        {
            Report(E.Run(new { cmd = "set_location", lat, lon }));
        }
        else
        {
            App.Window?.ShowNotice(new Notice("Type a latitude and longitude, for example 51.5072, -0.1276.", true, false));
        }
    }

    private void OnClearLocation(object sender, RoutedEventArgs e) => E.Fire(new { cmd = "clear_location" });

    private void OnOpenApp(object sender, RoutedEventArgs e) => Report(E.Run(new { cmd = "open_app", query = AppBox.Text }));

    private void OnProbeAudio(object sender, RoutedEventArgs e) => E.Fire(new { cmd = "probe_audio" });

    private static void Report(JsonObject r)
    {
        if (r["ok"]?.GetValue<bool>() == false)
        {
            App.Window?.ShowNotice(new Notice(r.Str("error"), true, false));
        }
    }

    // ----- iPhone log -----

    private async void OnLogs(object sender, RoutedEventArgs e)
    {
        if (_loading)
        {
            return;
        }
        bool on = LogsSwitch.IsOn;
        var r = await E.RunAsync(new { cmd = "logs", on });
        if (r["ok"]?.GetValue<bool>() == false)
        {
            App.Window?.ShowNotice(new Notice($"Log: {r.Str("error")}", true, false));
            _loading = true;
            LogsSwitch.IsOn = false;
            _loading = false;
            return;
        }
        if (on)
        {
            LogsExpander.IsExpanded = true;
            _logTimer.Start();
        }
        else
        {
            _logTimer.Stop();
        }
    }

    private void OnLogFilter(object sender, TextChangedEventArgs e)
    {
        _logSeq = 0;
        _logLines.Clear();
        LogText.Text = "";
    }

    private void PollLogs()
    {
        var r = E.Run(new { cmd = "logs_since", since = _logSeq, filter = LogFilter.Text });
        if (r["latest"] is JsonValue latest && latest.TryGetValue(out ulong seq))
        {
            _logSeq = Math.Max(seq, _logSeq);
        }
        if (r["lines"] is not JsonArray lines || lines.Count == 0)
        {
            return;
        }
        foreach (var line in lines)
        {
            _logLines.AddLast(line?.ToString() ?? "");
        }
        while (_logLines.Count > 400)
        {
            _logLines.RemoveFirst();
        }
        var sb = new StringBuilder();
        foreach (var l in _logLines)
        {
            sb.AppendLine(l);
        }
        LogText.Text = sb.ToString();
        LogText.SelectionStart = LogText.Text.Length;
    }

    private void OnLogsCopy(object sender, RoutedEventArgs e) => CopyToClipboard(LogText.Text);

    private void OnLogsClear(object sender, RoutedEventArgs e)
    {
        E.Run(new { cmd = "logs_clear" });
        _logSeq = 0;
        _logLines.Clear();
        LogText.Text = "";
    }

    // ----- About -----

    private async void OnCheckUpdate(object sender, RoutedEventArgs e)
    {
        App.Window?.ShowNotice(new Notice("Checking for updates...", false, true));
        var body = await E.ApiAsync("POST", "/api/update/check", new { channel = TagOf(ChannelBox) });
        App.Window?.ShowNotice(new Notice("", false, false));
        if (body is not JsonObject o)
        {
            return;
        }
        bool available = o.Bool("updateAvailable");
        _releaseUrl = o.Str("releaseUrl") is var u && u.Length > 0 ? u : o.Str("downloadUrl");
        UpdateCard.Visibility = Visibility.Visible;
        UpdateCard.Header = available ? $"iPhone Link v{o.Str("latestVersion")} is ready" : "Up to date";
        UpdateCard.Description = available ? o.Str("releaseNotes") : o.Str("message");
        DownloadButton.Visibility = available && _releaseUrl.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
    }

    private async void OnDownload(object sender, RoutedEventArgs e)
    {
        if (Uri.TryCreate(_releaseUrl, UriKind.Absolute, out var uri)
            && uri.Host.Equals("github.com", StringComparison.OrdinalIgnoreCase))
        {
            await Launcher.LaunchUriAsync(uri);
        }
    }

    private async void OnAutoUpdate(object sender, RoutedEventArgs e) => await Set(new { autoCheckUpdate = AutoUpdateSwitch.IsOn });

    private async void OnChannel(object sender, SelectionChangedEventArgs e) => await Set(new { updateChannel = TagOf(ChannelBox) });
}

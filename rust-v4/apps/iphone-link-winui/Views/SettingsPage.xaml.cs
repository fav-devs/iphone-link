using System.Globalization;
using System.Text;
using System.Text.Json.Nodes;
using IPhoneLink.Core;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace IPhoneLink.Views;

/// <summary>
/// The settings drawer, page by page as the Slint app: Controls, Display,
/// Audio, Input, iPhone, Connect, Developer and About.
/// </summary>
public sealed partial class SettingsPage : Page
{
    private static Engine E => Engine.Shared;

    private static readonly string[] Pages =
        ["Controls", "Display", "Audio", "Input", "iPhone", "Connect", "Developer", "About"];

    private bool _loading = true;
    private bool _keyboardShown;
    private bool _logsOn;
    private bool _remoteOn;
    private bool _liveOn;
    private bool _autoDim;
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
            await SaveCrop();
        };
        _volumeTimer.Tick += async (_, _) =>
        {
            _volumeTimer.Stop();
            await SaveVolume((int)PcVolumeSlider.Value);
        };
        _speedTimer.Tick += async (_, _) =>
        {
            _speedTimer.Stop();
            await SaveSpeed((int)SpeedSlider.Value);
        };
        _logTimer.Tick += (_, _) => PollLogs();

        VolumePill.Unit = "%";
        VolumePill.Committed += v => _ = SaveVolume(v);
        SpeedPill.Unit = "%";
        SpeedPill.Committed += v => _ = SaveSpeed(v);

        Rail0.IsChecked = true;

        Loaded += (_, _) =>
        {
            E.SettingsChanged += Load;
            E.StatusChanged += OnStatus;
            E.StateChanged += OnState;
            E.DevicesChanged += OnDevices;
            Reload();
        };
        Unloaded += (_, _) =>
        {
            E.SettingsChanged -= Load;
            E.StatusChanged -= OnStatus;
            E.StateChanged -= OnState;
            E.DevicesChanged -= OnDevices;
            Closed();
        };
    }

    /// <summary>The drawer opened: read everything again.</summary>
    public void Reload()
    {
        Load(E.Settings);
        LoadDev();
        OnStatus(E.Status);
        OnState(E.State);
        OnDevices(E.Devices);
    }

    /// <summary>The drawer closed: stop polling the log.</summary>
    public void Closed() => _logTimer.Stop();

    private void OnClose(object sender, RoutedEventArgs e) => App.Window?.SetSettingsOpen(false);

    // ================= the rail =================

    private void OnRail(object sender, RoutedEventArgs e)
    {
        if (sender is not RadioButton { Tag: string tag } || !int.TryParse(tag, out int page))
        {
            return;
        }
        StackPanel[] panels = [Page0, Page1, Page2, Page3, Page4, Page5, Page6, Page7];
        for (int i = 0; i < panels.Length; i++)
        {
            panels[i].Visibility = i == page ? Visibility.Visible : Visibility.Collapsed;
        }
        PageTitle.Text = Pages[page];
        PageScroll.ChangeView(null, 0, null, true);
    }

    /// <summary>DrawerAccordion: the header's Tag names the body; "Chevron" is added for its arrow.</summary>
    private void OnAccordion(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { Tag: string name } || FindName(name) is not UIElement body)
        {
            return;
        }
        bool open = body.Visibility != Visibility.Visible;
        body.Visibility = open ? Visibility.Visible : Visibility.Collapsed;
        if (FindName(name + "Chevron") is FontIcon chevron)
        {
            chevron.Glyph = open ? "\uE70D" : "\uE76C";
        }
    }

    // ================= reading the settings =================

    /// <summary>Checks the segment whose Tag is <paramref name="tag"/>, else the first.</summary>
    private static void Pick(string tag, params RadioButton[] segments)
    {
        var match = segments.FirstOrDefault(s => (s.Tag as string) == tag) ?? segments[0];
        match.IsChecked = true;
    }

    private static string TagOf(object sender) => (sender as FrameworkElement)?.Tag as string ?? "";

    private void Load(JsonObject s)
    {
        _loading = true;
        Pick(s.Str("theme") == "light" ? "light" : "dark", ThemeDark, ThemeLight);
        string profile = s.Str("deviceProfile") is { Length: > 0 } p ? p : "auto";
        Pick(profile, ProfileAuto, ProfileIphone, ProfileIpad);
        ProfileValue.Text = profile switch { "iphone" => "iPhone", "ipad" => "iPad (4:3)", _ => "Auto" };
        Pick(s.Bool("autoRotate") ? "on" : "off", AutoRotateOff, AutoRotateOn);
        Pick(s.Bool("immersiveMirroring") ? "on" : "off", ImmersiveOff, ImmersiveOn);
        Pick(s.Bool("zoomToFill") ? "on" : "off", ZoomOff, ZoomOn);
        var crop = s.Obj("crop");
        CropTop.Value = crop.Num("top");
        CropBottom.Value = crop.Num("bottom");
        CropLeft.Value = crop.Num("left");
        CropRight.Value = crop.Num("right");
        ShowCrop();

        string audioOut = s.Str("audioOut");
        Pick(audioOut is "device" or "bluetooth" ? audioOut : "pc", AudioPc, AudioDevice, AudioBt);
        int volume = (int)s.Num("audioVolume", 100);
        PcVolumeSlider.Value = volume;
        VolumePill.Value = volume;
        VolumeValue.Text = $"{volume}%";
        bool muted = s.Bool("audioMuted");
        MuteIcon.Glyph = muted ? "\uE74F" : "\uE767";
        MuteChip.Foreground = BrandBrushes.Get(muted ? "BrandDangerTextBrush" : "BrandTextBrush", this);
        string buffer = s.Str("audioBufferPreset") is { Length: > 0 } b ? b : "normal";
        Pick(buffer, BufferLow, BufferNormal, BufferHigh);
        BufferHint.Text = buffer switch
        {
            "low" => "Low: quickest",
            "high" => "High: for busy Wi-Fi",
            _ => "Normal: about 40 ms",
        };
        bool lipSync = s.Bool("lipSync");
        Pick(lipSync ? "on" : "off", LipSyncOff, LipSyncOn);
        LipSyncState.Text = lipSync ? "On" : "Off";
        LipSyncState.Foreground = BrandBrushes.Get(lipSync ? "BrandSuccessTextBrush" : "BrandMutedTextBrush", this);

        int speed = (int)s.Num("trackpadSpeed", 100);
        SpeedSlider.Value = speed;
        SpeedPill.Value = speed;
        SpeedValue.Text = $"{speed} %";
        ShowSpeedPreset(speed);
        Pick(s.Bool("crossPlatformShortcuts") ? "on" : "off", CrossOn, CrossOff);
        Pick(s.Bool("ctrlVPastesPc") ? "on" : "off", CtrlVOn, CtrlVOff);

        bool pin = s.Bool("hasUnlockPin");
        PinClear.Visibility = pin ? Visibility.Visible : Visibility.Collapsed;
        PinHint.Text = pin ? "Saved on this PC" : string.Empty;

        Pick(s.Str("transport") == "wifi" ? "wifi" : "usb", ConnCable, ConnWifi);
        ShowConnect();

        AutoUpdateSwitch.IsOn = s.Bool("autoCheckUpdate");
        string channel = s.Str("updateChannel") == "beta" ? "beta" : "stable";
        Pick(channel, ChannelStable, ChannelBeta);
        ChannelChip.Text = channel == "beta" ? "Beta" : "Stable";
        string version = s.Str("engineVersion");
        string name = version.Length > 0 ? $"iPhone Link v{version}" : "iPhone Link";
        VersionTitle.Text = name;
        VersionRun.Text = name;

        RotateTile.IsChecked = s.Bool("autoRotate");
        RotateState.Text = s.Bool("autoRotate") ? "Games" : "Off";
        ShowSoundTile();
        _loading = false;
    }

    private void LoadDev()
    {
        var r = E.Run(new { cmd = "dev_state" });
        var prefs = r.Obj("prefs");
        _loading = true;
        string tilt = prefs.Str("tiltMode") is { Length: > 0 } t ? t : "off";
        Pick(tilt, TiltOff, TiltMouse, TiltMotion);
        RecenterButton.Visibility = tilt == "motion" ? Visibility.Visible : Visibility.Collapsed;
        _autoDim = prefs.Bool("autoDim");
        AutoDimText.Text = $"Dim when mirroring starts: {(_autoDim ? "On" : "Off")}";
        _remoteOn = prefs.Bool("remoteMcp");
        _liveOn = prefs.Bool("liveOutput");
        LiveText.Text = $"Live output: {(_liveOn ? "On" : "Off")}";
        RemoteText.Text = $"Tailscale: {(_remoteOn ? "On" : "Off")}";
        _logsOn = r.Bool("logs");
        ShowLogsButton();
        _loading = false;
        AgentText.Text = r.Str("agent");
        if (_logsOn)
        {
            _logTimer.Start();
        }
    }

    private void OnStatus(StatusInfo s)
    {
        StealthTile.IsChecked = s.Stealth;
        StealthState.Text = s.Stealth ? "Screen dimmed" : "Off";
        StealthRowState.Text = s.Stealth ? "On" : "Off";
        StealthButtonText.Text = $"Stealth dim: {(s.Stealth ? "On" : "Off")}";
        AudioStatus.Text = s.PcAudio
            ? "Playing the iPhone's sound on this PC"
            : "PC audio is ready (it turns on when mirroring starts)";
        RecordText.Text = s.Recording || s.RecordingWaiting ? "Stop recording" : "Record";
        ShowSoundTile();
    }

    private void ShowSoundTile()
    {
        bool muted = E.Settings.Bool("audioMuted");
        bool pc = E.Status.PcAudio;
        SoundTile.IsChecked = !muted && pc;
        SoundState.Text = muted ? "Muted" : pc ? "On this PC" : "iPhone only";
        SoundTileIcon.Glyph = muted ? "\uE74F" : "\uE767";
    }

    private void OnState(MirrorState s) => ShowConnect();

    private void OnDevices(IReadOnlyList<DeviceCard> devices)
    {
        DeviceCountBadge.Visibility = devices.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        DeviceCountText.Text = devices.Count.ToString(CultureInfo.InvariantCulture);
        ShowConnect();
    }

    private async Task Set(object patch)
    {
        if (!_loading)
        {
            await E.SetAsync(patch);
        }
    }

    private static void Notice(string text, bool error = false) => App.Window?.ShowNotice(new Notice(text, error, false));

    // ================= 0 Controls =================

    private async void OnSoundTile(object sender, RoutedEventArgs e)
    {
        await Actions.ToggleMuteAsync();
        ShowSoundTile();
    }

    private async void OnStealthTile(object sender, RoutedEventArgs e)
    {
        StealthTile.IsChecked = E.Status.Stealth;
        await Actions.ToggleStealthAsync();
    }

    private async void OnRotateTile(object sender, RoutedEventArgs e) =>
        await E.SetAsync(new { autoRotate = !E.Settings.Bool("autoRotate") });

    private async void OnKeyboardTile(object sender, RoutedEventArgs e)
    {
        _keyboardShown = !_keyboardShown;
        KeyboardTile.IsChecked = _keyboardShown;
        KeyboardState.Text = _keyboardShown ? "Shown" : "Hidden";
        await Actions.ToggleKeyboardAsync();
    }

    private void OnHwKey(object sender, RoutedEventArgs e) => Actions.Press(TagOf(sender));

    private async void OnPaste(object sender, RoutedEventArgs e) => await Actions.PasteClipboardAsync();

    private void OnCopyText(object sender, RoutedEventArgs e) => Actions.CopyText();

    private void OnGrabLink(object sender, RoutedEventArgs e) => Actions.GrabLink();

    private async void OnWake(object sender, RoutedEventArgs e) => await Actions.WakeUnlockAsync();

    private async void OnLock(object sender, RoutedEventArgs e) => await Actions.LockAsync();

    // ================= 1 Display =================

    private async void OnTheme(object sender, RoutedEventArgs e) => await Set(new { theme = TagOf(sender) });

    private async void OnProfile(object sender, RoutedEventArgs e)
    {
        if (_loading)
        {
            return;
        }
        Actions.Report(await E.ApiAsync("POST", "/api/settings/device-profile", new { deviceProfile = TagOf(sender) }));
        E.Fire(new { cmd = "settings" });
    }

    private async void OnAutoRotate(object sender, RoutedEventArgs e) => await Set(new { autoRotate = TagOf(sender) == "on" });

    private async void OnImmersive(object sender, RoutedEventArgs e) => await Set(new { immersiveMirroring = TagOf(sender) == "on" });

    private async void OnZoom(object sender, RoutedEventArgs e) => await Set(new { zoomToFill = TagOf(sender) == "on" });

    private void ShowCrop()
    {
        CropTopValue.Text = $"{(int)CropTop.Value} pt";
        CropBottomValue.Text = $"{(int)CropBottom.Value} pt";
        CropLeftValue.Text = $"{(int)CropLeft.Value} pt";
        CropRightValue.Text = $"{(int)CropRight.Value} pt";
    }

    private void OnCrop(object sender, RangeBaseValueChangedEventArgs e)
    {
        if (CropTopValue is null)
        {
            return;
        }
        ShowCrop();
        if (!_loading)
        {
            _cropTimer.Stop();
            _cropTimer.Start();
        }
    }

    private Task SaveCrop() => E.SetAsync(new
    {
        crop = new
        {
            top = (int)CropTop.Value,
            bottom = (int)CropBottom.Value,
            left = (int)CropLeft.Value,
            right = (int)CropRight.Value,
        },
    });

    private void OnCropReset(object sender, RoutedEventArgs e)
    {
        CropTop.Value = CropBottom.Value = CropLeft.Value = CropRight.Value = 0;
    }

    private async void OnCropSave(object sender, RoutedEventArgs e)
    {
        _cropTimer.Stop();
        await SaveCrop();
        CropSaveText.Text = "Saved";
        await Task.Delay(1800);
        CropSaveText.Text = "Save crop";
    }

    // ================= 2 Audio =================

    private async void OnAudioOut(object sender, RoutedEventArgs e)
    {
        if (_loading)
        {
            return;
        }
        string target = TagOf(sender);
        await E.SetAsync(new { audioOut = target });
        Actions.Report(await E.ApiAsync("POST", "/api/audio", new { audioOut = target }));
    }

    private async void OnMute(object sender, RoutedEventArgs e) => await Actions.ToggleMuteAsync();

    private void OnPcVolume(object sender, RangeBaseValueChangedEventArgs e)
    {
        if (VolumeValue is null)
        {
            return;
        }
        VolumeValue.Text = $"{(int)e.NewValue}%";
        if (!_loading)
        {
            _volumeTimer.Stop();
            _volumeTimer.Start();
        }
    }

    private async Task SaveVolume(int v)
    {
        await E.SetAsync(new { audioVolume = v, pcVolume = v });
        await E.ApiAsync("POST", "/api/audio", new { volume = v });
    }

    private async void OnBuffer(object sender, RoutedEventArgs e) => await Set(new { audioBufferPreset = TagOf(sender) });

    private async void OnLipSync(object sender, RoutedEventArgs e) => await Set(new { lipSync = TagOf(sender) == "on" });

    private async void OnStartAudio(object sender, RoutedEventArgs e) =>
        Actions.Report(await E.ApiAsync("POST", "/api/audio", new { audioOut = "pc", muted = false, forceStream = true }));

    // ================= 3 Input =================

    private void ShowSpeedPreset(int speed)
    {
        foreach (var r in new[] { SpeedSlow, SpeedNormal, SpeedFast })
        {
            r.IsChecked = (r.Tag as string) == speed.ToString(CultureInfo.InvariantCulture);
        }
    }

    private async void OnSpeedPreset(object sender, RoutedEventArgs e)
    {
        if (int.TryParse(TagOf(sender), out int speed))
        {
            await SaveSpeed(speed);
        }
    }

    private void OnSpeed(object sender, RangeBaseValueChangedEventArgs e)
    {
        if (SpeedValue is null)
        {
            return;
        }
        SpeedValue.Text = $"{(int)e.NewValue} %";
        if (!_loading)
        {
            _speedTimer.Stop();
            _speedTimer.Start();
        }
    }

    private Task SaveSpeed(int speed) => E.SetAsync(new { trackpadSpeed = speed });

    private async void OnCross(object sender, RoutedEventArgs e) => await Set(new { crossPlatformShortcuts = TagOf(sender) == "on" });

    private async void OnCtrlV(object sender, RoutedEventArgs e) => await Set(new { ctrlVPastesPc = TagOf(sender) == "on" });

    private async void OnClearCache(object sender, RoutedEventArgs e) => await Actions.ClearCopyCacheAsync();

    private async void OnKeyboard(object sender, RoutedEventArgs e) => await Actions.ToggleKeyboardAsync();

    // ================= 4 iPhone =================

    private async void OnStealth(object sender, RoutedEventArgs e) => await Actions.ToggleStealthAsync();

    private void OnAutoDim(object sender, RoutedEventArgs e)
    {
        _autoDim = !_autoDim;
        E.Run(new { cmd = "auto_dim", on = _autoDim });
        AutoDimText.Text = $"Dim when mirroring starts: {(_autoDim ? "On" : "Off")}";
    }

    private async void OnPinSave(object sender, RoutedEventArgs e)
    {
        string pin = PinBox.Password.Trim();
        if (pin.Length is not (4 or 6) || !pin.All(char.IsAsciiDigit))
        {
            Notice("The passcode is 4 or 6 digits.", true);
            return;
        }
        await E.SetAsync(new { unlockPin = pin });
        PinBox.Password = "";
        Notice("Passcode saved.");
    }

    private async void OnPinRemove(object sender, RoutedEventArgs e)
    {
        await E.SetAsync(new { unlockPin = "" });
        PinBox.Password = "";
        Notice("Passcode removed.");
    }

    private async void OnWipe(object sender, RoutedEventArgs e)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            Title = "Clear the passcode and copied text?",
            Content = "The saved passcode and the text and pictures kept for Copy text and Grab link are deleted.",
            PrimaryButtonText = "Clear",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Close,
        };
        if (await dialog.ShowAsync() == ContentDialogResult.Primary)
        {
            await E.SetAsync(new { unlockPin = "" });
            Actions.Report(await E.ApiAsync("POST", "/api/device/wipe-privacy-data", new { }));
            Notice("Cleared.");
        }
    }

    // ================= 5 Connect =================

    private void ShowConnect()
    {
        bool wifi = ConnWifi.IsChecked == true;
        int count = E.Devices.Count;
        ConnStatus.Text = count > 0
            ? (count == 1 ? "1 iPhone found." : $"{count} iPhones found.")
            : wifi ? "Ready to scan for iPhones on your network." : "Plug in the cable, unlock the iPhone and tap Trust.";
        ConnStatus.Foreground = BrandBrushes.Get(count > 0 || wifi ? "BrandSuccessTextBrush" : "BrandMutedTextBrush", this);
        WifiButtons.Visibility = wifi ? Visibility.Visible : Visibility.Collapsed;
        bool active = E.State.IsActive;
        StartStopText.Text = active ? "Stop mirroring" : "Start mirroring";
        StartStopButton.Style = (Style)Application.Current.Resources[active ? "BrandDangerButtonStyle" : "BrandPrimaryButtonStyle"];
    }

    private async void OnConnTransport(object sender, RoutedEventArgs e)
    {
        if (ConnStatus is null)
        {
            return;
        }
        ShowConnect();
        await Set(new { transport = TagOf(sender) });
    }

    private void OnStartStop(object sender, RoutedEventArgs e)
    {
        if (E.State.IsActive)
        {
            Actions.Stop();
        }
        else
        {
            App.Window?.Home?.Start("auto");
        }
    }

    private void OnAirPlay(object sender, RoutedEventArgs e) => App.Window?.Home?.Start("airplay");

    private async void OnWifiSetup(object sender, RoutedEventArgs e)
    {
        App.Window?.ShowNotice(new Notice("Setting up Wi-Fi...", false, true));
        string udid = E.Devices.FirstOrDefault(d => d.Selected)?.Udid ?? "";
        Actions.Report(await E.ApiAsync("POST", "/api/wifi/pair", new { udid }));
        E.Fire(new { cmd = "refresh" });
    }

    private async void OnWifiScan(object sender, RoutedEventArgs e)
    {
        App.Window?.ShowNotice(new Notice("Looking for iPhones on this network...", false, true));
        var r = await E.ApiAsync("POST", "/api/wifi/scan", new { });
        App.Window?.ShowNotice(new Notice("", false, false));
        Actions.Report(r);
        E.Fire(new { cmd = "refresh" });
    }

    private void OnIpKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Enter)
        {
            OnConnectIp(sender, e);
        }
    }

    private async void OnConnectIp(object sender, RoutedEventArgs e)
    {
        var r = await E.RunAsync(new { cmd = "connect_ip", ip = IpBox.Text });
        if (r["ok"]?.GetValue<bool>() != true)
        {
            Notice(r.Str("error"), true);
        }
    }

    private void OnRefreshDevices(object sender, RoutedEventArgs e) => E.Fire(new { cmd = "refresh" });

    private async void OnDiagnostics(object sender, RoutedEventArgs e)
    {
        App.Window?.ShowNotice(new Notice("Checking...", false, true));
        var body = await E.ApiAsync("POST", "/api/driver/diagnostics", new { });
        App.Window?.ShowNotice(new Notice("", false, false));
        string report = body is JsonObject o
            ? (o.Str("report") is { Length: > 0 } r ? r : (o["diagnostics"]?.ToJsonString(new() { WriteIndented = true }) ?? o.ToJsonString()))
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

    private async void OnDeveloperMode(object sender, RoutedEventArgs e)
    {
        App.Window?.ShowNotice(new Notice("Asking the iPhone...", false, true));
        Actions.Report(await E.ApiAsync("POST", "/api/device/unlock-developer-mode", new { }));
    }

    private async void OnRepair(object sender, RoutedEventArgs e)
    {
        App.Window?.ShowNotice(new Notice("Repairing the Apple driver...", false, true));
        Actions.Report(await E.ApiAsync("POST", "/api/driver/repair", new { }));
    }

    private async void OnHevc(object sender, RoutedEventArgs e) =>
        Actions.Report(await E.ApiAsync("POST", "/api/system/install_hevc", new { }));

    private async void OnCopyLog(object sender, RoutedEventArgs e)
    {
        CopyLogText.Text = "Copying...";
        var r = await E.RunAsync(new { cmd = "diagnostic_log" });
        string text = r.Str("text");
        if (text.Length > 0)
        {
            CopyToClipboard(text);
        }
        CopyLogText.Text = text.Length > 0 ? "Copied" : "Copy failed";
        await Task.Delay(1800);
        CopyLogText.Text = "Copy diagnostic log";
    }

    private async void OnOpenLogs(object sender, RoutedEventArgs e)
    {
        var r = await E.RunAsync(new { cmd = "logs_folder" });
        string path = r.Str("path");
        if (path.Length == 0)
        {
            Notice("No logs folder on this PC.", true);
            return;
        }
        Directory.CreateDirectory(path);
        System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("explorer.exe", $"\"{path}\"") { UseShellExecute = true });
    }

    // ================= 6 Developer =================

    private static void CopyToClipboard(string text)
    {
        var data = new DataPackage();
        data.SetText(text);
        Clipboard.SetContent(data);
    }

    private void OnScreenshot(object sender, RoutedEventArgs e) => Actions.Screenshot();

    private async void OnRecord(object sender, RoutedEventArgs e) => await Actions.ToggleRecordAsync();

    private void OnOpenFolder(object sender, RoutedEventArgs e) => MainWindow.OpenMediaFolder(TagOf(sender));

    private void OnDeviceRotate(object sender, RoutedEventArgs e) =>
        E.Fire(new { cmd = "device_rotate", direction = TagOf(sender) });

    private void OnTilt(object sender, RoutedEventArgs e)
    {
        string mode = TagOf(sender);
        RecenterButton.Visibility = mode == "motion" ? Visibility.Visible : Visibility.Collapsed;
        if (!_loading)
        {
            E.Run(new { cmd = "tilt_mode", mode });
            App.Window?.Home?.RefreshTiltMode();
        }
    }

    private void OnRecenter(object sender, RoutedEventArgs e) => E.Fire(new { cmd = "tilt_recenter" });

    private void OnPlace(object sender, RoutedEventArgs e)
    {
        var parts = TagOf(sender).Split(',');
        if (parts.Length == 2)
        {
            LatBox.Text = parts[0];
            LonBox.Text = parts[1];
            OnSetLocation(sender, e);
        }
    }

    private void OnSetLocation(object sender, RoutedEventArgs e)
    {
        if (double.TryParse(LatBox.Text.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out double lat)
            && double.TryParse(LonBox.Text.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out double lon))
        {
            Report(E.Run(new { cmd = "set_location", lat, lon }));
        }
        else
        {
            Notice("Type a latitude and a longitude, for example 51.5072 and -0.1276.", true);
        }
    }

    private void OnClearLocation(object sender, RoutedEventArgs e) => E.Fire(new { cmd = "clear_location" });

    private void OnAppKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Enter)
        {
            OnOpenApp(sender, e);
        }
    }

    private void OnOpenApp(object sender, RoutedEventArgs e) => Report(E.Run(new { cmd = "open_app", query = AppBox.Text }));

    private void OnProbeAudio(object sender, RoutedEventArgs e) => E.Fire(new { cmd = "probe_audio" });

    private static void Report(JsonObject r)
    {
        if (r["ok"]?.GetValue<bool>() == false)
        {
            Notice(r.Str("error"), true);
        }
    }

    private void OnCopyMcp(object sender, RoutedEventArgs e)
    {
        var r = E.Run(new { cmd = "mcp_setup" });
        CopyToClipboard(r.Str("text"));
        Notice(r.Bool("remote")
            ? "Copied the Tailscale setup (it contains the access token: keep it private)."
            : $"Copied: {r.Str("text")}");
    }

    private void OnRemote(object sender, RoutedEventArgs e)
    {
        var r = E.Run(new { cmd = "remote_mcp", on = !_remoteOn });
        Notice(r.Str("message"));
        LoadDev();
    }

    private void OnNewToken(object sender, RoutedEventArgs e)
    {
        var r = E.Run(new { cmd = "new_mcp_token" });
        Notice(r.Str("message"));
    }

    private void OnLiveOutput(object sender, RoutedEventArgs e)
    {
        var r = E.Run(new { cmd = "live_output", on = !_liveOn });
        if (r["ok"]?.GetValue<bool>() == false)
        {
            Notice(r.Str("error"), true);
            _liveOn = false;
        }
        else
        {
            _liveOn = r.Bool("on");
            Notice(r.Str("message"));
        }
        LiveText.Text = $"Live output: {(_liveOn ? "On" : "Off")}";
    }

    private void OnCopyLiveLink(object sender, RoutedEventArgs e)
    {
        var r = E.Run(new { cmd = "live_link" });
        if (r["ok"]?.GetValue<bool>() == false)
        {
            Notice(r.Str("error"), true);
            return;
        }
        CopyToClipboard(r.Str("text"));
        Notice("Copied the live output link. Open it in a browser, or add it to OBS as a browser source.");
    }

    /// <summary>Turns the live output on if it is off, then opens its page in the browser.</summary>
    private void OnOpenLive(object sender, RoutedEventArgs e)
    {
        if (!_liveOn)
        {
            OnLiveOutput(sender, e);
            if (!_liveOn)
            {
                return;
            }
        }
        var r = E.Run(new { cmd = "live_link" });
        string url = r.Str("text");
        if (!url.StartsWith("http://127.0.0.1:", StringComparison.Ordinal))
        {
            Notice(r["ok"]?.GetValue<bool>() == false ? r.Str("error") : "No live output link.", true);
            return;
        }
        System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(url) { UseShellExecute = true });
    }

    private void OnStartWda(object sender, RoutedEventArgs e) => E.Fire(new { cmd = "start_wda" });

    // ----- iPhone log -----

    private void ShowLogsButton()
    {
        LogsText.Text = _logsOn ? "Pause" : "Stream";
        LogsIcon.Glyph = _logsOn ? "\uE769" : "\uE768";
    }

    private async void OnLogs(object sender, RoutedEventArgs e)
    {
        bool on = !_logsOn;
        var r = await E.RunAsync(new { cmd = "logs", on });
        if (r["ok"]?.GetValue<bool>() == false)
        {
            Notice($"Log: {r.Str("error")}", true);
            return;
        }
        _logsOn = on;
        ShowLogsButton();
        if (on)
        {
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

    // ================= 7 About =================

    private async void OnCheckUpdate(object sender, RoutedEventArgs e)
    {
        App.Window?.ShowNotice(new Notice("Checking for updates...", false, true));
        string channel = ChannelBeta.IsChecked == true ? "beta" : "stable";
        var body = await E.ApiAsync("POST", "/api/update/check", new { channel });
        App.Window?.ShowNotice(new Notice("", false, false));
        if (body is not JsonObject o)
        {
            return;
        }
        bool available = o.Bool("updateAvailable");
        _releaseUrl = o.Str("releaseUrl") is { Length: > 0 } u ? u : o.Str("downloadUrl");
        UpdateText.Visibility = Visibility.Visible;
        UpdateText.Text = available ? $"Update ready: iPhone Link v{o.Str("latestVersion")}" : (o.Str("message") is { Length: > 0 } m ? m : "Up to date.");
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

    private async void OnSource(object sender, RoutedEventArgs e) =>
        await Launcher.LaunchUriAsync(new Uri("https://github.com/fav-devs/iphone-link"));

    private async void OnAutoUpdate(object sender, RoutedEventArgs e) => await Set(new { autoCheckUpdate = AutoUpdateSwitch.IsOn });

    private async void OnChannel(object sender, RoutedEventArgs e)
    {
        if (ChannelChip is null)
        {
            return;
        }
        ChannelChip.Text = TagOf(sender) == "beta" ? "Beta" : "Stable";
        await Set(new { updateChannel = TagOf(sender) });
    }
}

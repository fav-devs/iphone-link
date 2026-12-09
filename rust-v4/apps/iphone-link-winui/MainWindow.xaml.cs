using System.Runtime.InteropServices;
using System.Text.Json.Nodes;
using IPhoneLink.Core;
using IPhoneLink.Views;
using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Animation;
using Windows.System;

namespace IPhoneLink;

public sealed partial class MainWindow : Window
{
    private readonly DispatcherTimer _noticeTimer = new() { Interval = TimeSpan.FromSeconds(5) };

    public MainWindow()
    {
        InitializeComponent();
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "AppIcon.ico"));
        SizeToPhone();

        ContentFrame.Navigate(typeof(HomePage));
        ContentFrame.Navigated += (_, _) =>
        {
            AppTitleBar.IsBackButtonVisible = ContentFrame.CanGoBack;
            SettingsButton.Visibility = ContentFrame.Content is HomePage ? Visibility.Visible : Visibility.Collapsed;
        };

        BuildMoreMenu();
        var e = Engine.Shared;
        e.StateChanged += OnState;
        e.StatusChanged += OnStatus;
        e.NoticeRaised += ShowNotice;
        e.DecisionNeeded += OnDecision;
        e.ShortcutPressed += Actions.RunShortcut;
        e.SettingsChanged += ApplyTheme;
        ApplyTheme(e.Settings);
        OnState(e.State);

        _noticeTimer.Tick += (_, _) =>
        {
            _noticeTimer.Stop();
            NoticeBar.IsOpen = false;
        };

        var fullScreen = new KeyboardAccelerator { Key = VirtualKey.F11 };
        fullScreen.Invoked += (_, a) =>
        {
            ToggleFullScreen();
            a.Handled = true;
        };
        Root.KeyboardAccelerators.Add(fullScreen);

        Closed += (_, _) => Engine.Shared.Shutdown();
    }

    // ----- the window -----

    [LibraryImport("user32.dll")]
    private static partial uint GetDpiForWindow(nint hwnd);

    private double Scale
    {
        get
        {
            uint dpi = GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this));
            return dpi > 0 ? dpi / 96.0 : 1.0;
        }
    }

    /// <summary>Opens about the size of the Slint app's phone window.</summary>
    private void SizeToPhone()
    {
        double s = Scale;
        var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        int h = Math.Min((int)(900 * s), area.Height - (int)(40 * s));
        int w = Math.Min((int)(470 * s), area.Width);
        AppWindow.Resize(new Windows.Graphics.SizeInt32(w, h));
        AppWindow.Move(new Windows.Graphics.PointInt32(
            area.X + (area.Width - w) / 2, area.Y + (area.Height - h) / 2));
    }

    public void ToggleFullScreen()
    {
        bool full = AppWindow.Presenter.Kind == AppWindowPresenterKind.FullScreen;
        AppWindow.SetPresenter(full ? AppWindowPresenterKind.Overlapped : AppWindowPresenterKind.FullScreen);
    }

    public bool AlwaysOnTop
    {
        get => AppWindow.Presenter is OverlappedPresenter p && p.IsAlwaysOnTop;
        set
        {
            if (AppWindow.Presenter is OverlappedPresenter p)
            {
                p.IsAlwaysOnTop = value;
            }
        }
    }

    public void BringToFront()
    {
        if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } p)
        {
            p.Restore();
        }
        AppWindow.Show();
        Activate();
    }

    private void ApplyTheme(JsonObject settings)
    {
        var theme = settings.Str("theme") switch
        {
            "light" => ElementTheme.Light,
            "dark" => ElementTheme.Dark,
            _ => ElementTheme.Default,
        };
        Root.RequestedTheme = theme;
        bool dark = theme == ElementTheme.Dark
            || (theme == ElementTheme.Default && Application.Current.RequestedTheme == ApplicationTheme.Dark);
        var tb = AppWindow.TitleBar;
        tb.ButtonForegroundColor = dark ? Colors.White : Colors.Black;
        tb.ButtonHoverForegroundColor = dark ? Colors.White : Colors.Black;
        tb.ButtonHoverBackgroundColor = dark ? Microsoft.UI.ColorHelper.FromArgb(0x18, 0xFF, 0xFF, 0xFF) : Microsoft.UI.ColorHelper.FromArgb(0x10, 0, 0, 0);
        tb.ButtonBackgroundColor = Colors.Transparent;
        tb.ButtonInactiveBackgroundColor = Colors.Transparent;
    }

    // ----- navigation -----

    private void OnSettings(object sender, RoutedEventArgs e) =>
        ContentFrame.Navigate(typeof(SettingsPage), null, new DrillInNavigationTransitionInfo());

    private void OnBackRequested(TitleBar sender, object args)
    {
        if (ContentFrame.CanGoBack)
        {
            ContentFrame.GoBack();
        }
    }

    // ----- engine events -----

    private void OnState(MirrorState s)
    {
        (string text, Brush dot) = s.Phase switch
        {
            Phase.Streaming => (s.AirPlay ? "AirPlay" : s.Fps > 0 ? $"Mirroring · {s.Fps:0} fps" : "Mirroring", Brand("BrandSuccessBrush")),
            Phase.Connecting when s.Reconnecting => ("Reconnecting", Brand("BrandWarningBrush")),
            Phase.Connecting when s.WaitingForAirPlay => ("Waiting for AirPlay", Brand("BrandAccentBrush")),
            Phase.Connecting => ("Connecting", Brand("BrandAccentBrush")),
            Phase.Error => ("Error", Brand("BrandDangerBrush")),
            _ => ("Ready", Brand("BrandIdleBrush")),
        };
        StatusText.Text = text;
        StatusDot.Fill = dot;
        MirrorTools.Visibility = s.Phase == Phase.Streaming ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnStatus(StatusInfo s)
    {
        bool rec = s.Recording || s.RecordingWaiting;
        RecordingDot.Visibility = rec ? Visibility.Visible : Visibility.Collapsed;
        RecordingText.Visibility = rec ? Visibility.Visible : Visibility.Collapsed;
        RecordingText.Text = s.RecordingWaiting ? "REC…" : s.RecordingLabel;
        RecordButton.IsChecked = rec;
    }

    private static Brush Brand(string key) => (Brush)Application.Current.Resources[key];

    public void ShowNotice(Notice n)
    {
        if (n.Text.Length == 0)
        {
            NoticeBar.IsOpen = false;
            return;
        }
        NoticeBar.Message = n.Text;
        NoticeBar.Severity = n.Error ? InfoBarSeverity.Error : n.Busy ? InfoBarSeverity.Informational : InfoBarSeverity.Success;
        NoticeProgress.Visibility = n.Busy ? Visibility.Visible : Visibility.Collapsed;
        NoticeBar.IsOpen = true;
        _noticeTimer.Stop();
        if (!n.Busy)
        {
            _noticeTimer.Interval = TimeSpan.FromSeconds(n.Error ? 8 : 4);
            _noticeTimer.Start();
        }
    }

    private async void OnDecision(StartDecision d)
    {
        bool hevc = d.Reason == "hevc_mft_missing";
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot,
            Title = hevc ? "This PC can't play HEVC video yet" : "Mirror over AirPlay",
            Content = new TextBlock
            {
                TextWrapping = TextWrapping.Wrap,
                Text = hevc
                    ? "Full control needs the HEVC Video Extension from Microsoft. Install it, or mirror over AirPlay (view and audio only)."
                    : "Full control needs iOS 27 or later. This iPhone can mirror over AirPlay instead: you see and hear it, but the PC can't control it.",
            },
            PrimaryButtonText = hevc ? "Install HEVC" : "Use AirPlay",
            SecondaryButtonText = hevc ? "Use AirPlay" : "",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Primary,
        };
        var r = await dialog.ShowAsync();
        if (hevc && r == ContentDialogResult.Primary)
        {
            Actions.Report(await Engine.Shared.ApiAsync("POST", "/api/system/install_hevc", new { }));
        }
        else if ((!hevc && r == ContentDialogResult.Primary) || (hevc && r == ContentDialogResult.Secondary))
        {
            Engine.Shared.Fire(new { cmd = "start", udid = d.Udid, transport = d.Transport, mode = "airplay" });
        }
    }

    // ----- toolbar -----

    private void OnScreenshot(object sender, RoutedEventArgs e) => Actions.Screenshot();

    private async void OnRecord(object sender, RoutedEventArgs e) => await Actions.ToggleRecordAsync();

    private void OnCopyText(object sender, RoutedEventArgs e) => Actions.CopyText();

    private void OnStop(object sender, RoutedEventArgs e) => Actions.Stop();

    private void BuildMoreMenu()
    {
        void Add(string text, string glyph, string? keys, Action run)
        {
            var item = new MenuFlyoutItem { Text = text, Icon = new FontIcon { Glyph = glyph } };
            if (keys is not null)
            {
                item.KeyboardAcceleratorTextOverride = keys;
            }
            item.Click += (_, _) => run();
            MoreMenu.Items.Add(item);
        }
        void Sep() => MoreMenu.Items.Add(new MenuFlyoutSeparator());

        Add("Paste this PC's clipboard", "", "Alt+V", () => _ = Actions.PasteClipboardAsync());
        Add("Copy the text on the screen", "", "Alt+C", Actions.CopyText);
        Add("Copy the link on the screen", "", "Alt+B", Actions.GrabLink);
        Add("Clear the copy cache", "", "Alt+R", () => _ = Actions.ClearCopyCacheAsync());
        Sep();
        Add("Rotate", "", "Alt+H", () => Actions.Rotate());
        Add("Show the iPhone's keyboard", "", "Ctrl+K", () => _ = Actions.ToggleKeyboardAsync());
        Add("Notifications", "", null, () => Actions.Press("notifications"));
        Add("Control Center", "", null, () => Actions.Press("control_center"));
        Add("Volume up", "", null, () => Actions.Press("volume-up"));
        Add("Volume down", "", null, () => Actions.Press("volume-down"));
        Sep();
        Add("Dim the iPhone's screen", "", "Alt+D", () => _ = Actions.ToggleStealthAsync());
        Add("Wake and unlock", "", "Alt+U", () => _ = Actions.WakeUnlockAsync());
        Add("Lock", "", "Alt+L", () => _ = Actions.LockAsync());
        Add("Mute the sound", "", "Alt+M", () => _ = Actions.ToggleMuteAsync());
        Sep();
        var onTop = new ToggleMenuFlyoutItem { Text = "Keep on top", Icon = new FontIcon { Glyph = "" } };
        onTop.Click += (_, _) => AlwaysOnTop = onTop.IsChecked;
        MoreMenu.Items.Add(onTop);
        Add("Full screen", "", "F11", ToggleFullScreen);
        Add("Open the screenshots folder", "", null, () => OpenMediaFolder("Pictures"));
        Add("Open the recordings folder", "", null, () => OpenMediaFolder("Videos"));
    }

    public static void OpenMediaFolder(string folder)
    {
        var r = Engine.Shared.Run(new { cmd = "media_dir", folder });
        string path = r.Str("path");
        if (path.Length > 0)
        {
            _ = Launcher.LaunchFolderPathAsync(path);
        }
    }
}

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
        // 48 px window buttons, the height of the bar and its icons.
        AppWindow.TitleBar.PreferredHeightOption = Microsoft.UI.Windowing.TitleBarHeightOption.Tall;
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "AppIcon.ico"));
        SizeToPhone();

        ContentFrame.Navigate(typeof(HomePage));

        BuildMoreMenu();
        var e = Engine.Shared;
        e.StateChanged += OnState;
        e.StatusChanged += OnStatus;
        e.NoticeRaised += ShowNotice;
        e.DecisionNeeded += OnDecision;
        e.ShortcutPressed += Actions.RunShortcut;
        e.SettingsChanged += ApplyTheme;
        e.DevicesChanged += _ => OnState(Engine.Shared.State);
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
    // ----- the header -----

    private void OnHeaderChanged(object sender, SizeChangedEventArgs e) => PlaceStatusPill();

    /// <summary>
    /// Centres the status chip on the window when it fits between the title
    /// and the icons. Narrower, the title's text goes first, then the chip
    /// sits just after the app icon, and in the narrowest window it is hidden
    /// (the iPhone's screen shows what is happening).
    /// </summary>
    private void PlaceStatusPill()
    {
        double width = Root.ActualWidth;
        if (width < 1)
        {
            return;
        }
        double s = Scale;
        double gap = 10;
        double right = width - RightTools.ActualWidth - RightTools.Margin.Right - AppWindow.TitleBar.RightInset / s;
        double iconEdge = AppWindow.TitleBar.LeftInset / s + 46;

        StatusPill.Visibility = Visibility.Visible;
        StatusPill.Measure(new Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity));
        double pill = StatusPill.DesiredSize.Width;

        // The title's text is about 90 px wide in the brand font.
        bool centred = (width + pill) / 2 <= right - gap;
        bool titleFits = centred && (width - pill) / 2 >= iconEdge + 90 + gap;
        AppTitleBar.Title = titleFits ? "iPhone Link" : string.Empty;
        if (centred && (width - pill) / 2 >= iconEdge + gap)
        {
            StatusPill.HorizontalAlignment = HorizontalAlignment.Center;
            StatusPill.Margin = new Thickness(0);
        }
        else if (iconEdge + pill <= right - gap)
        {
            StatusPill.HorizontalAlignment = HorizontalAlignment.Left;
            StatusPill.Margin = new Thickness(iconEdge, 0, 0, 0);
        }
        else
        {
            StatusPill.Visibility = Visibility.Collapsed;
        }
    }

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
        FullScreenIcon.Glyph = full ? "\uE740" : "\uE73F";
    }

    private void OnFullScreen(object sender, RoutedEventArgs e) => ToggleFullScreen();

    public HomePage? Home => ContentFrame.Content as HomePage;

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
        SoundIcon.Glyph = settings.Bool("audioMuted") ? "\uE74F" : "\uE767";
    }

    // ----- the settings drawer -----

    private int _grewBy;

    private void OnSettings(object sender, RoutedEventArgs e) => SetSettingsOpen(Drawer.Visibility != Visibility.Visible);

    /// <summary>
    /// Opens or closes the drawer. As in the Slint app the window grows by
    /// the drawer's width, so the iPhone keeps its size; a maximized or full
    /// screen window shares its width instead.
    /// </summary>
    public void SetSettingsOpen(bool open)
    {
        if (open == (Drawer.Visibility == Visibility.Visible))
        {
            return;
        }
        bool canResize = AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Restored };
        if (open)
        {
            if (SettingsFrame.Content is null)
            {
                SettingsFrame.Navigate(typeof(SettingsPage), null, new SuppressNavigationTransitionInfo());
            }
            else if (SettingsFrame.Content is SettingsPage page)
            {
                page.Reload();
            }
            if (canResize)
            {
                var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
                int add = (int)Math.Round(Drawer.Width * Scale);
                var size = AppWindow.Size;
                var pos = AppWindow.Position;
                int w = Math.Min(size.Width + add, area.Width);
                _grewBy = w - size.Width;
                int x = Math.Min(pos.X, area.X + area.Width - w);
                AppWindow.MoveAndResize(new Windows.Graphics.RectInt32(Math.Max(area.X, x), pos.Y, w, size.Height));
            }
            Drawer.Visibility = Visibility.Visible;
        }
        else
        {
            Drawer.Visibility = Visibility.Collapsed;
            (SettingsFrame.Content as SettingsPage)?.Closed();
            if (canResize && _grewBy > 0)
            {
                var size = AppWindow.Size;
                AppWindow.Resize(new Windows.Graphics.SizeInt32(Math.Max(size.Width - _grewBy, 320), size.Height));
            }
            _grewBy = 0;
        }
        SettingsButton.Background = open ? Brand("BrandAccentSoftBrush") : new SolidColorBrush(Colors.Transparent);
        SettingsButton.Foreground = Brand(open ? "BrandAccentTextBrush" : "BrandTextSecondaryBrush");
    }

    private async void OnSound(object sender, RoutedEventArgs e) => await Actions.ToggleMuteAsync();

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
        if (s.Phase == Phase.Idle && Engine.Shared.Devices.Any(d => d.Online))
        {
            dot = Brand("BrandSuccessBrush");
        }
        StatusText.Text = text;
        PlaceStatusPill();
        StatusDot.Fill = dot;
        TintPill(dot is SolidColorBrush b && b.Color != ((SolidColorBrush)Brand("BrandIdleBrush")).Color ? b.Color : null);
        MirrorTools.Visibility = s.Phase == Phase.Streaming ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnStatus(StatusInfo s)
    {
        bool rec = s.Recording || s.RecordingWaiting;
        RecordingDot.Visibility = rec ? Visibility.Visible : Visibility.Collapsed;
        RecordingText.Visibility = rec ? Visibility.Visible : Visibility.Collapsed;
        RecordingText.Text = s.RecordingWaiting ? "REC…" : s.RecordingLabel;
        RecordButton.Foreground = Brand(rec ? "BrandDangerTextBrush" : "BrandTextSecondaryBrush");
    }

    /// <summary>The status chip in its state's colour, as the Slint top bar; neutral when idle.</summary>
    private void TintPill(Windows.UI.Color? tint)
    {
        if (tint is Windows.UI.Color c)
        {
            StatusPill.Background = new SolidColorBrush(Windows.UI.Color.FromArgb(0x1F, c.R, c.G, c.B));
            StatusPill.BorderBrush = new SolidColorBrush(Windows.UI.Color.FromArgb(0x66, c.R, c.G, c.B));
            StatusText.Foreground = new SolidColorBrush(c);
        }
        else
        {
            StatusPill.ClearValue(Border.BackgroundProperty);
            StatusPill.ClearValue(Border.BorderBrushProperty);
            StatusText.ClearValue(TextBlock.ForegroundProperty);
        }
    }

    private Brush Brand(string key) => BrandBrushes.Get(key, Root);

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

        Add("Paste this PC's clipboard", "\uE77F", "Alt+V", () => _ = Actions.PasteClipboardAsync());
        Add("Copy the text on the screen", "\uE8C8", "Alt+C", Actions.CopyText);
        Add("Copy the link on the screen", "\uE71B", "Alt+B", Actions.GrabLink);
        Add("Clear the copy cache", "\uE894", "Alt+R", () => _ = Actions.ClearCopyCacheAsync());
        Sep();
        Add("Rotate", "\uE7AD", "Alt+H", () => Actions.Rotate());
        Add("Show the iPhone's keyboard", "\uE765", "Ctrl+K", () => _ = Actions.ToggleKeyboardAsync());
        Add("Notifications", "\uEA8F", null, () => Actions.Press("notifications"));
        Add("Control Center", "\uE9E9", null, () => Actions.Press("control_center"));
        Add("Volume up", "\uE995", null, () => Actions.Press("volume-up"));
        Add("Volume down", "\uE993", null, () => Actions.Press("volume-down"));
        Sep();
        Add("Dim the iPhone's screen", "\uE793", "Alt+D", () => _ = Actions.ToggleStealthAsync());
        Add("Wake and unlock", "\uE785", "Alt+U", () => _ = Actions.WakeUnlockAsync());
        Add("Lock", "\uE72E", "Alt+L", () => _ = Actions.LockAsync());
        Add("Mute the sound", "\uE74F", "Alt+M", () => _ = Actions.ToggleMuteAsync());
        Sep();
        var onTop = new ToggleMenuFlyoutItem { Text = "Keep on top", Icon = new FontIcon { Glyph = "\uE718" } };
        onTop.Click += (_, _) => AlwaysOnTop = onTop.IsChecked;
        MoreMenu.Items.Add(onTop);
        Add("Full screen", "\uE740", "F11", ToggleFullScreen);
        Add("Open the screenshots folder", "\uE838", null, () => OpenMediaFolder("Pictures"));
        Add("Open the recordings folder", "\uE838", null, () => OpenMediaFolder("Videos"));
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

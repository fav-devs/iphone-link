using System.Numerics;
using System.Text.Json.Nodes;
using IPhoneLink.Core;
using Microsoft.UI.Composition;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Hosting;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Animation;
using Microsoft.UI.Xaml.Media.Media3D;
using Microsoft.UI.Xaml.Shapes;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;
using Windows.UI;
using Windows.UI.Core;

namespace IPhoneLink.Views;

/// <summary>
/// The Slint app's home and stage on one phone frame. Idle (or after an
/// error) the screen shows the start button and the dock picks the iPhone
/// and cable or Wi-Fi; connecting, the orb and the steps; mirroring, the
/// video and the phone dock.
/// </summary>
public sealed partial class HomePage : Page
{
    private static Engine E => Engine.Shared;

    private enum View { Home, Connecting, Mirroring }

    private View _view = View.Home;
    private nint _swapChain;
    private bool _syncing;
    private bool _pointerDown;
    private Windows.Foundation.Point _lastPoint;
    private char _highSurrogate;
    private string _dismissedError = "";
    private DateTime _startedAt = DateTime.MinValue;
    private readonly DispatcherTimer _startCheck = new() { Interval = TimeSpan.FromSeconds(4.5) };

    // Tilt (off, mouse or motion), eased towards its target every frame.
    private string _tiltMode = "off";
    private Vector2 _tilt;
    private Vector2 _tiltTarget;
    private bool _rendering;
    private Windows.Foundation.Point _pagePointer;

    private Storyboard? _orbPulse;

    public HomePage()
    {
        InitializeComponent();
        _orbPulse = Resources["OrbPulse"] as Storyboard;
        PickerFlyout.Closed += (_, _) => DeviceChevron.Glyph = "\uE76C";
        // If the engine still says idle a moment after Start, go back home.
        _startCheck.Tick += (_, _) =>
        {
            _startCheck.Stop();
            OnState(E.State);
        };
        SetTransportTab(E.Settings.Str("transport") == "wifi" ? "wifi" : "usb");

        Loaded += (_, _) =>
        {
            E.StateChanged += OnState;
            E.VideoChanged += OnVideo;
            E.DevicesChanged += OnDevices;
            E.SettingsChanged += OnSettings;
            OnSettings(E.Settings);
            OnDevices(E.Devices);
            OnState(E.State);
            RefreshTiltMode();
        };
        Unloaded += (_, _) =>
        {
            E.StateChanged -= OnState;
            E.VideoChanged -= OnVideo;
            E.DevicesChanged -= OnDevices;
            E.SettingsChanged -= OnSettings;
            StopTilt();
        };
    }

    // ================= the iPhone, cable or Wi-Fi =================

    private string Transport => WifiTab.IsChecked == true ? "wifi" : "usb";

    private void SetTransportTab(string transport)
    {
        _syncing = true;
        if (transport == "wifi")
        {
            WifiTab.IsChecked = true;
        }
        else
        {
            CableTab.IsChecked = true;
        }
        _syncing = false;
    }

    private void OnSettings(JsonObject s)
    {
        if (s.ContainsKey("transport"))
        {
            SetTransportTab(s.Str("transport") == "wifi" ? "wifi" : "usb");
        }
        LayoutPhone();
        UpdateDocks();
    }

    private async void OnTransportChecked(object sender, RoutedEventArgs e)
    {
        UpdateStandby();
        if (_syncing || E.State.IsActive)
        {
            return;
        }
        if (E.Settings.Str("transport") != Transport)
        {
            await E.SetAsync(new { transport = Transport });
        }
    }

    private IReadOnlyList<DeviceCard> _devices = [];

    private DeviceCard? SelectedDevice =>
        _devices.FirstOrDefault(d => d.Selected) ?? _devices.FirstOrDefault();

    private void OnDevices(IReadOnlyList<DeviceCard> devices)
    {
        _devices = devices;
        var d = SelectedDevice;
        DeviceName.Text = d is null
            ? (E.State.IsActive ? "Connecting..." : "No iPhone found")
            : d.Name.Length > 0 ? d.Name : d.Title;
        DeviceDot.Fill = Brand(d is { Online: true } ? "BrandSuccessBrush" : "BrandIdleBrush");
        DeviceCount.Text = $"{devices.Count} devices";
        DeviceCount.Visibility = devices.Count > 1 ? Visibility.Visible : Visibility.Collapsed;
        DeviceChevron.Visibility = d is null ? Visibility.Collapsed : Visibility.Visible;

        // An iPhone that is only on one of cable and Wi-Fi: pick that one,
        // so Start does not look for a cable that is not there.
        if (d is not null && !E.State.IsActive)
        {
            if (d.Wifi && !d.Usb && Transport == "usb")
            {
                SetTransportTab("wifi");
                _ = E.SetAsync(new { transport = "wifi" });
            }
            else if (d.Usb && !d.Wifi && Transport == "wifi")
            {
                SetTransportTab("usb");
                _ = E.SetAsync(new { transport = "usb" });
            }
        }
        BuildPicker();
        UpdateStandby();
    }

    private void OnDeviceRow(object sender, RoutedEventArgs e)
    {
        if (_devices.Count > 0 && !E.State.IsActive)
        {
            BuildPicker();
            DeviceChevron.Glyph = "\uE70D";
            FlyoutBase.ShowAttachedFlyout(DeviceRow);
        }
    }

    /// <summary>The picker: one row per iPhone, a dot, its name and model.</summary>
    private void BuildPicker()
    {
        PickerList.Children.Clear();
        PickerList.Width = Math.Max(240, HomeDock.ActualWidth - 2);
        PickerList.Children.Add(new TextBlock
        {
            Text = "Devices",
            Style = (Style)Application.Current.Resources["BrandSmallStyle"],
            FontFamily = (FontFamily)Application.Current.Resources["BrandFont"],
            Margin = new Thickness(8, 4, 0, 4),
        });
        foreach (var d in _devices)
        {
            bool selected = d == SelectedDevice;
            var row = new Grid { ColumnSpacing = 10 };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.Children.Add(new Ellipse
            {
                Width = 8,
                Height = 8,
                VerticalAlignment = VerticalAlignment.Center,
                Fill = Brand(d.Online ? "BrandSuccessBrush" : "BrandIdleBrush"),
            });
            var texts = new StackPanel { Spacing = 1, VerticalAlignment = VerticalAlignment.Center };
            texts.Children.Add(new TextBlock
            {
                Text = d.Name.Length > 0 ? d.Name : d.Title,
                Style = (Style)Application.Current.Resources["BrandLabelStyle"],
            });
            texts.Children.Add(new TextBlock
            {
                Text = $"{d.Model} · {d.Badge}",
                Style = (Style)Application.Current.Resources["BrandSmallStyle"],
                Foreground = Brand(selected ? "BrandAccentTextBrush" : "BrandMutedTextBrush"),
            });
            Grid.SetColumn(texts, 1);
            row.Children.Add(texts);
            if (selected)
            {
                var check = new FontIcon { Glyph = "\uE73E", FontSize = 14, Foreground = Brand("BrandAccentTextBrush") };
                Grid.SetColumn(check, 2);
                row.Children.Add(check);
            }
            var button = new Button
            {
                Style = (Style)Application.Current.Resources["BrandButtonStyle"],
                Background = selected ? Brand("BrandAccentSoftBrush") : new SolidColorBrush(Microsoft.UI.Colors.Transparent),
                BorderThickness = new Thickness(0),
                Height = 46,
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(10, 0, 10, 0),
                HorizontalContentAlignment = HorizontalAlignment.Stretch,
                Content = row,
                Tag = d.Udid,
            };
            button.Click += OnPick;
            PickerList.Children.Add(button);
        }
    }

    private void OnPick(object sender, RoutedEventArgs e)
    {
        PickerFlyout.Hide();
        DeviceChevron.Glyph = "\uE76C";
        if (sender is Button { Tag: string udid })
        {
            _ = E.ApiAsync("POST", "/api/device/select", new { udid });
            E.Fire(new { cmd = "refresh" });
        }
    }

    private void OnRefresh(object sender, RoutedEventArgs e)
    {
        if (!E.State.IsActive)
        {
            E.Fire(new { cmd = "refresh" });
        }
    }

    // ================= start, stop, errors =================

    /// <summary>Cable or Wi-Fi as the tab says, unless the iPhone is only on the other.</summary>
    private string StartTransport()
    {
        var d = SelectedDevice;
        string tr = Transport;
        if (d is not null)
        {
            if (tr == "usb" && !d.Usb && d.Wifi)
            {
                tr = "wifi";
            }
            else if (tr == "wifi" && !d.Wifi && d.Usb)
            {
                tr = "usb";
            }
        }
        return tr;
    }

    private void OnStart(object sender, RoutedEventArgs e) => Start("auto");

    public void Start(string mode)
    {
        if (E.State.IsActive)
        {
            return;
        }
        _dismissedError = "";
        _startedAt = DateTime.UtcNow;
        E.Fire(new { cmd = "start", udid = SelectedDevice?.Udid ?? "", transport = StartTransport(), mode });
        SetView(View.Connecting);
        UpdateOverlay();
        _startCheck.Stop();
        _startCheck.Start();
    }

    private void OnCancel(object sender, RoutedEventArgs e)
    {
        Actions.Stop();
        _startedAt = DateTime.MinValue;
        SetView(View.Home);
    }

    private void OnDismissError(object sender, RoutedEventArgs e)
    {
        _dismissedError = E.State.Error.Length > 0 ? E.State.Error : "error";
        UpdateStandby();
    }

    private async void OnCopyLog(object sender, RoutedEventArgs e)
    {
        CopyLogText.Text = DockCopyLogText.Text = "Copying...";
        var r = await E.RunAsync(new { cmd = "diagnostic_log" });
        string text = r.Str("text");
        bool ok = text.Length > 0;
        if (ok)
        {
            var data = new DataPackage();
            data.SetText(text);
            Clipboard.SetContent(data);
        }
        CopyLogText.Text = DockCopyLogText.Text = ok ? "Copied" : "Copy failed";
        await Task.Delay(1800);
        CopyLogText.Text = "Copy log";
        DockCopyLogText.Text = "Copy diagnostic log";
    }

    /// <summary>The error to show, unless it was dismissed.</summary>
    private string ErrorText
    {
        get
        {
            var s = E.State;
            if (s.Phase != Phase.Error)
            {
                return "";
            }
            string text = s.Error.Length > 0 ? s.Error : "Unlock the iPhone, check the cable or Wi-Fi, and try again.";
            return _dismissedError.Length > 0 && (_dismissedError == s.Error || _dismissedError == "error") ? "" : text;
        }
    }

    // ================= what the phone shows =================

    private bool JustStarted => DateTime.UtcNow - _startedAt < TimeSpan.FromSeconds(4);

    private void OnState(MirrorState s)
    {
        View view = s.Phase switch
        {
            Phase.Streaming when E.Video.HasFrame => View.Mirroring,
            Phase.Streaming or Phase.Connecting => View.Connecting,
            // Right after Start the engine can still say idle for a moment.
            Phase.Idle when _view == View.Connecting && JustStarted => View.Connecting,
            _ => View.Home,
        };
        if (s.Phase != Phase.Error)
        {
            _dismissedError = "";
        }
        SetView(view);
        UpdateOverlay();
        UpdateStandby();
        UpdateDocks();
    }

    private void OnVideo(VideoInfo v)
    {
        if (E.State.Phase == Phase.Streaming)
        {
            SetView(v.HasFrame ? View.Mirroring : View.Connecting);
        }
        LayoutPhone();
    }

    private void SetView(View view)
    {
        bool changed = view != _view;
        _view = view;
        Standby.Visibility = view == View.Home ? Visibility.Visible : Visibility.Collapsed;
        Island.Visibility = Standby.Visibility;
        Overlay.Visibility = view == View.Connecting ? Visibility.Visible : Visibility.Collapsed;
        StageInput.Visibility = view == View.Mirroring ? Visibility.Visible : Visibility.Collapsed;
        if (view == View.Connecting)
        {
            _orbPulse?.Begin();
        }
        else
        {
            _orbPulse?.Stop();
        }
        if (changed)
        {
            LayoutPhone();
            UpdateDocks();
            if (view == View.Mirroring)
            {
                StageInput.Focus(FocusState.Programmatic);
            }
        }
    }

    // Phone sizes, as the Slint home: compact below 360 high, no text below
    // 140 wide, no phone at all in a very small window.
    private bool _compact;
    private bool _tiny;
    private bool _phoneShown = true;

    /// <summary>The idle screen: title, the start button, what to do next.</summary>
    private void UpdateStandby()
    {
        var d = SelectedDevice;
        bool hasDevice = d is not null;
        string error = ErrorText;
        bool hasError = error.Length > 0;
        // Room on the phone for the error, else it goes in the dock.
        bool errorOnPhone = hasError && _phoneShown && StageHost.ActualHeight + HomeDock.ActualHeight >= 600 && StageHost.ActualWidth >= 240;
        bool ready = d is { Online: true };
        bool wifi = Transport == "wifi";

        (Color a, Color b, Color c, double mid) = hasError
            ? (Color.FromArgb(255, 0x4A, 0x21, 0x29), Color.FromArgb(255, 0x2A, 0x15, 0x19), Color.FromArgb(255, 0x1B, 0x18, 0x20), 0.5)
            : hasDevice && ready
                ? (Color.FromArgb(255, 0x1D, 0x3A, 0x63), Color.FromArgb(255, 0x13, 0x23, 0x3D), Color.FromArgb(255, 0x2A, 0x1B, 0x3D), 0.45)
                : (Color.FromArgb(255, 0x1C, 0x1C, 0x1F), Color.FromArgb(255, 0x14, 0x14, 0x16), Color.FromArgb(255, 0x1B, 0x18, 0x20), 0.6);
        StandbyStop0.Color = a;
        StandbyStop1.Color = b;
        StandbyStop1.Offset = mid;
        StandbyStop2.Color = c;

        StandbyKicker.Text = hasError ? "Couldn't connect" : !hasDevice ? "iPhone Link" : ready ? "Ready to mirror" : "Not reachable";
        StandbyKicker.Foreground = new SolidColorBrush(hasError ? Color.FromArgb(255, 0xFF, 0x9B, 0x9B) : Color.FromArgb(0xA6, 0xFF, 0xFF, 0xFF));
        StandbyKicker.Visibility = _compact ? Visibility.Collapsed : Visibility.Visible;
        StandbyTitle.Text = hasDevice ? (d!.Model.Length > 0 ? d.Model : d.Title) : "Connect your iPhone";
        StandbyTitle.FontSize = _compact ? 15 : 20;
        StandbyTitle.Visibility = _tiny ? Visibility.Collapsed : Visibility.Visible;

        PlayButton.Visibility = hasDevice ? Visibility.Visible : Visibility.Collapsed;
        double size = _compact ? 58 : 76;
        PlayButton.Width = PlayButton.Height = size;
        PlayButton.CornerRadius = new CornerRadius(size / 2);
        PlayIcon.FontSize = size * 0.34;
        PlayIcon.Glyph = hasError ? "\uE72C" : "\uE768";
        PlayIcon.Margin = new Thickness(hasError ? 0 : size * 0.06, 0, 0, 0);
        ToolTipService.SetToolTip(PlayButton, hasError ? "Try again" : "Start mirroring");
        WaitingDisc.Visibility = hasDevice ? Visibility.Collapsed : Visibility.Visible;
        WaitingIcon.Glyph = wifi ? "\uE701" : "\uECF0";

        StandbyLabel.Text = hasDevice && hasError ? "Try again"
            : hasDevice ? "Start mirroring"
            : wifi ? "Searching your network" : "Plug in a cable";
        StandbyLabel.Margin = new Thickness(0, _compact ? 4 : 10, 0, 0);
        StandbyLabel.Visibility = _tiny ? Visibility.Collapsed : Visibility.Visible;
        StandbyDetail.Text = errorOnPhone ? error
            : hasDevice ? d!.Line
            : wifi ? "Keep the iPhone unlocked and on the same Wi-Fi. Set up Wi-Fi once over USB first."
            : "Unlock the iPhone and tap Trust when it asks.";
        StandbyDetail.Foreground = new SolidColorBrush(Color.FromArgb(errorOnPhone ? (byte)0xC7 : (byte)0x99, 0xFF, 0xFF, 0xFF));
        StandbyDetail.Visibility = _tiny ? Visibility.Collapsed : Visibility.Visible;

        StandbyErrorActions.Visibility = errorOnPhone ? Visibility.Visible : Visibility.Collapsed;
        BuildChips(d, errorOnPhone);

        DockError.Visibility = hasError && !errorOnPhone ? Visibility.Visible : Visibility.Collapsed;
        DockErrorText.Text = error;
        DockStart.Visibility = !_phoneShown && hasDevice ? Visibility.Visible : Visibility.Collapsed;
    }

    /// <summary>The link chips under the start button (USB, Wi-Fi, Offline).</summary>
    private void BuildChips(DeviceCard? d, bool errorOnPhone)
    {
        StandbyChips.Children.Clear();
        StandbyChips.Visibility = _compact || errorOnPhone ? Visibility.Collapsed : Visibility.Visible;
        var green = Color.FromArgb(255, 0x4B, 0xE0, 0x8E);
        var greenFill = Color.FromArgb(0x33, 0x31, 0xCF, 0x76);
        if (d is null)
        {
            return;
        }
        if (d.Usb)
        {
            StandbyChips.Children.Add(Chip("USB", "\uECF0", green, greenFill, false));
        }
        if (d.Wifi)
        {
            StandbyChips.Children.Add(Chip("Wi-Fi", "\uE701", green, greenFill, false));
        }
        if (!d.Online)
        {
            StandbyChips.Children.Add(Chip("Offline", "", Color.FromArgb(0xB3, 0xFF, 0xFF, 0xFF), Color.FromArgb(0x1A, 0xFF, 0xFF, 0xFF), true));
        }
    }

    private static Border Chip(string label, string glyph, Color tint, Color fill, bool dot)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 5 };
        var brush = new SolidColorBrush(tint);
        if (dot)
        {
            row.Children.Add(new Ellipse { Width = 6, Height = 6, Fill = brush, VerticalAlignment = VerticalAlignment.Center });
        }
        if (glyph.Length > 0)
        {
            row.Children.Add(new FontIcon { Glyph = glyph, FontSize = 11, Foreground = brush });
        }
        row.Children.Add(new TextBlock
        {
            Text = label,
            FontSize = 10.5,
            FontFamily = (FontFamily)Application.Current.Resources["BrandFont"],
            Foreground = brush,
            VerticalAlignment = VerticalAlignment.Center,
        });
        return new Border
        {
            Style = (Style)Application.Current.Resources["BrandChipStyle"],
            Background = new SolidColorBrush(fill),
            Child = row,
        };
    }

    /// <summary>The connecting screen: the orb, the steps, or the AirPlay help.</summary>
    private void UpdateOverlay()
    {
        var s = E.State;
        bool airplay = s.WaitingForAirPlay;
        OverlayIcon.Glyph = airplay ? "\uEC15" : "\uE8EA";
        string name = SelectedDevice?.Model ?? "";
        OverlayTitle.Text = name.Length > 0 ? name : "iPhone";
        OverlayKicker.Text = s.Reconnecting ? "Reconnecting to" : airplay ? "Waiting for AirPlay from" : "Connecting to";
        StepsRow.Visibility = airplay ? Visibility.Collapsed : Visibility.Visible;
        AirPlaySteps.Visibility = airplay ? Visibility.Visible : Visibility.Collapsed;
        OverlayDetail.Text = airplay ? "View and sound only. The PC can't control the iPhone over AirPlay." : s.Detail;
        OverlayDetail.Visibility = OverlayDetail.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;

        int step = s.ConnectStep;
        SetStep(Step1Dot, Step1Check, Step1Now, Step1Label, step > 1 ? 2 : 1);
        SetStep(Step2Dot, Step2Check, Step2Now, Step2Label, step > 2 ? 2 : step == 2 ? 1 : 0);
        SetStep(Step3Dot, Step3Check, Step3Now, Step3Label, step == 3 ? 1 : 0);
        Step1Line.Fill = step > 1 ? Brand("BrandSuccessBrush") : Faint;
        Step2Line.Fill = step > 2 ? Brand("BrandSuccessBrush") : Faint;
    }

    private Brush Brand(string key) => BrandBrushes.Get(key, this);

    private static readonly Brush Faint = new SolidColorBrush(Color.FromArgb(0x33, 0xFF, 0xFF, 0xFF));
    private static readonly Brush StepEdge = new SolidColorBrush(Color.FromArgb(0x4D, 0xFF, 0xFF, 0xFF));
    private static readonly Brush StepMuted = new SolidColorBrush(Color.FromArgb(0xB3, 0xFF, 0xFF, 0xFF));
    private static readonly Brush White = new SolidColorBrush(Microsoft.UI.Colors.White);

    /// <summary>ConnectStep: 0 to do (a ring), 1 now (accent, a dot), 2 done (green, a tick).</summary>
    private void SetStep(Border dot, FontIcon check, Ellipse now, TextBlock label, int state)
    {
        dot.Background = state switch
        {
            2 => Brand("BrandSuccessBrush"),
            1 => Brand("BrandAccentBrush"),
            _ => null,
        };
        dot.BorderBrush = state == 0 ? StepEdge : null;
        dot.BorderThickness = new Thickness(state == 0 ? 1.5 : 0);
        check.Visibility = state == 2 ? Visibility.Visible : Visibility.Collapsed;
        now.Visibility = state == 1 ? Visibility.Visible : Visibility.Collapsed;
        label.Foreground = state == 0 ? StepMuted : White;
        label.FontFamily = (FontFamily)Application.Current.Resources[state == 1 ? "BrandFont" : "BrandFontMedium"];
    }

    // ================= the docks =================

    private bool _dockHover;

    private void UpdateDocks()
    {
        bool home = _view == View.Home;
        HomeDock.Visibility = home ? Visibility.Visible : Visibility.Collapsed;
        bool mirroring = _view == View.Mirroring;
        bool immersive = E.Settings.Bool("immersiveMirroring");
        bool control = mirroring && !E.State.AirPlay;
        Dock.Visibility = mirroring ? Visibility.Visible : Visibility.Collapsed;
        Dock.IsHitTestVisible = control;
        Dock.Opacity = !control ? 0.4 : immersive && !_dockHover ? 0 : 1;
    }

    private void OnPagePointerMoved(object sender, PointerRoutedEventArgs e)
    {
        _pagePointer = e.GetCurrentPoint(PageRoot).Position;
        bool near = PageRoot.ActualHeight - _pagePointer.Y < 110;
        if (near != _dockHover)
        {
            _dockHover = near;
            UpdateDocks();
        }
    }

    // ================= the phone's size =================

    private void OnStageSizeChanged(object sender, SizeChangedEventArgs e) => LayoutPhone();

    /// <summary>
    /// Idle, the phone is an iPhone's shape sized as the Slint home; while
    /// connecting or mirroring it takes the picture's shape. With "Zoom to
    /// fill" a landscape picture fills the stage's width and the screen
    /// crops the rest.
    /// </summary>
    private void LayoutPhone()
    {
        double stageW = StageHost.ActualWidth, stageH = StageHost.ActualHeight;
        if (stageW < 40 || stageH < 40)
        {
            return;
        }
        bool fullScreen = App.Window?.AppWindow.Presenter.Kind == Microsoft.UI.Windowing.AppWindowPresenterKind.FullScreen;
        bool ipad = E.Settings.Str("deviceProfile") == "ipad";
        double sw, sh, vw, vh, bezel, radius;

        if (_view == View.Home)
        {
            double aspect = ipad ? 0.75 : 0.4615;
            double h = Math.Max(0, Math.Min(Math.Min(stageH - 28, (stageW - 56) / aspect), 600));
            double w = h * aspect;
            _phoneShown = stageH + HomeDock.ActualHeight >= 380 && stageW >= 200 && h >= 120;
            _compact = h < 360;
            _tiny = w < 140;
            bezel = _compact ? 4 : 6;
            PhoneFrame.Visibility = _phoneShown ? Visibility.Visible : Visibility.Collapsed;
            PhoneFrame.Width = w;
            PhoneFrame.Height = h;
            double outer = w * (ipad ? 0.07 : 0.16);
            Bezel.CornerRadius = new CornerRadius(outer);
            BuildBody(w, h, outer);
            radius = Math.Max(0, outer - bezel);
            sw = w - 2 * bezel;
            sh = h - 2 * bezel;
            Screen.Margin = new Thickness(bezel);
            StandbyContent.Padding = new Thickness(18, _compact ? 40 : 70, 18, _compact ? 18 : 34);
            Island.Width = w * 0.3;
            Island.Height = w * 0.085;
            Island.CornerRadius = new CornerRadius(w * 0.085 / 2);
            Island.Margin = new Thickness(0, bezel + h * 0.022, 0, 0);
            Island.Visibility = ipad ? Visibility.Collapsed : Visibility.Visible;
            ClipScreen(sw, sh, radius, sw, sh);
            UpdateStandby();
            return;
        }

        PhoneFrame.Visibility = Visibility.Visible;
        double availW = stageW - 32;
        double availH = stageH - 24;
        var v = E.Video;
        double pic = v.Aspect;
        bezel = fullScreen ? 0 : Math.Clamp(Math.Min(availW, availH) * 0.02, 5, 8);

        sw = Math.Min(availW - 2 * bezel, (availH - 2 * bezel) * pic);
        sh = sw / pic;
        vw = sw;
        vh = sh;
        bool zoom = E.Settings.Bool("zoomToFill") && v.Landscape && v.HasFrame;
        if (zoom && sw < availW - 2 * bezel)
        {
            // Fill the width; the screen shows the middle of the picture.
            sw = availW - 2 * bezel;
            vw = sw;
            vh = vw / pic;
            sh = Math.Min(vh, availH - 2 * bezel);
        }

        PhoneFrame.Width = sw + 2 * bezel;
        PhoneFrame.Height = sh + 2 * bezel;
        Screen.Margin = new Thickness(bezel);
        StageInput.Width = vw;
        StageInput.Height = vh;

        radius = fullScreen ? 0 : Math.Min(sw, sh) * (ipad ? 0.06 : 0.13);
        Bezel.CornerRadius = new CornerRadius(radius + bezel);
        BuildBody(sw + 2 * bezel, sh + 2 * bezel, radius + bezel);
        ClipScreen(sw, sh, radius, vw, vh);
    }

    /// <summary>
    /// Rounds the screen. XAML's CornerRadius rounds the standby and connecting
    /// screens but not a SwapChainPanel's picture, so the engine's shader
    /// rounds the picture itself (<c>video_corner</c>, in swap chain pixels).
    /// Zoomed, the picture is larger than the screen and stays square.
    /// </summary>
    private void ClipScreen(double w, double h, double radius, double vw, double vh)
    {
        var corners = new CornerRadius(radius);
        Screen.CornerRadius = corners;
        Standby.CornerRadius = corners;
        Overlay.CornerRadius = corners;
        _videoRadius = vw > w + 1 || vh > h + 1 ? 0 : radius;
        SendVideoCorner();
    }

    private double _videoRadius;
    private double _sentVideoRadius = -1;

    private void SendVideoCorner()
    {
        double px = Math.Round(_videoRadius * VideoPanel.CompositionScaleX, 1);
        if (_swapChain != 0 && px != _sentVideoRadius)
        {
            _sentVideoRadius = px;
            E.Run(new { cmd = "video_corner", radius = px });
        }
    }

    // ----- the video -----

    private void OnVideoPanelLoaded(object sender, RoutedEventArgs e)
    {
        if (_swapChain != 0)
        {
            return;
        }
        var r = E.Run(new { cmd = "swapchain" });
        if (r["ok"]?.GetValue<bool>() != true)
        {
            App.Window?.ShowNotice(new Notice(r.Str("error"), true, false));
            return;
        }
        _swapChain = (nint)(r["ptr"]?.GetValue<long>() ?? 0);
        if (!SwapChainBridge.Attach(VideoPanel, _swapChain))
        {
            _swapChain = 0;
            App.Window?.ShowNotice(new Notice("The video could not be shown in this window.", true, false));
            return;
        }
        ResizeSwapChain();
        SendVideoCorner();
    }

    private void OnVideoPanelSizeChanged(object sender, SizeChangedEventArgs e) => ResizeSwapChain();

    private void OnVideoPanelScaleChanged(SwapChainPanel sender, object args)
    {
        ResizeSwapChain();
        SendVideoCorner();
    }

    /// <summary>The swap chain is the panel's size in pixels, so the picture is sharp.</summary>
    private void ResizeSwapChain()
    {
        if (_swapChain == 0 || VideoPanel.ActualWidth < 1 || VideoPanel.ActualHeight < 1)
        {
            return;
        }
        float sx = VideoPanel.CompositionScaleX, sy = VideoPanel.CompositionScaleY;
        int w = (int)Math.Round(VideoPanel.ActualWidth * sx);
        int h = (int)Math.Round(VideoPanel.ActualHeight * sy);
        E.Run(new { cmd = "video_resize", width = w, height = h });
        SwapChainBridge.SetInverseScale(_swapChain, sx, sy);
    }

    // ----- touch: the mouse on the picture -----

    private bool CanControl => E.State.Phase == Phase.Streaming && !E.State.AirPlay && E.Video.HasFrame;

    private (double, double) Norm(Windows.Foundation.Point p) =>
        (Math.Clamp(p.X / Math.Max(1, VideoPanel.ActualWidth), 0, 1),
         Math.Clamp(p.Y / Math.Max(1, VideoPanel.ActualHeight), 0, 1));

    private void OnVideoPointerPressed(object sender, PointerRoutedEventArgs e)
    {
        StageInput.Focus(FocusState.Pointer);
        var pt = e.GetCurrentPoint(VideoPanel);
        if (!CanControl || !pt.Properties.IsLeftButtonPressed)
        {
            return;
        }
        VideoPanel.CapturePointer(e.Pointer);
        _pointerDown = true;
        _lastPoint = pt.Position;
        var (x, y) = Norm(pt.Position);
        Engine.Pointer(0, x, y);
        e.Handled = true;
    }

    private void OnVideoPointerMoved(object sender, PointerRoutedEventArgs e)
    {
        if (!_pointerDown)
        {
            return;
        }
        _lastPoint = e.GetCurrentPoint(VideoPanel).Position;
        var (x, y) = Norm(_lastPoint);
        Engine.Pointer(1, x, y);
        e.Handled = true;
    }

    private void OnVideoPointerReleased(object sender, PointerRoutedEventArgs e)
    {
        if (!_pointerDown)
        {
            return;
        }
        _pointerDown = false;
        _lastPoint = e.GetCurrentPoint(VideoPanel).Position;
        var (x, y) = Norm(_lastPoint);
        Engine.Pointer(2, x, y);
        VideoPanel.ReleasePointerCapture(e.Pointer);
        e.Handled = true;
    }

    private void OnVideoPointerEnded(object sender, PointerRoutedEventArgs e)
    {
        if (!_pointerDown)
        {
            return;
        }
        _pointerDown = false;
        var (x, y) = Norm(_lastPoint);
        Engine.Pointer(2, x, y);
    }

    private void OnVideoWheel(object sender, PointerRoutedEventArgs e)
    {
        if (!CanControl)
        {
            return;
        }
        var pt = e.GetCurrentPoint(VideoPanel);
        var (x, y) = Norm(pt.Position);
        int delta = pt.Properties.MouseWheelDelta;
        bool horizontal = pt.Properties.IsHorizontalMouseWheel;
        bool ctrl = e.KeyModifiers.HasFlag(VirtualKeyModifiers.Control);
        // A horizontal wheel is positive to the right.
        Engine.Wheel(x, y, horizontal ? delta : 0, horizontal ? 0 : delta, ctrl);
        e.Handled = true;
    }

    // ----- keyboard: typing goes to the iPhone -----

    private static bool Down(VirtualKey k) =>
        InputKeyboardSource.GetKeyStateForCurrentThread(k).HasFlag(CoreVirtualKeyStates.Down);

    private void OnStageKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.F11)
        {
            App.Window?.ToggleFullScreen();
            e.Handled = true;
            return;
        }
        if (e.Key == VirtualKey.Escape
            && App.Window?.AppWindow.Presenter.Kind == Microsoft.UI.Windowing.AppWindowPresenterKind.FullScreen)
        {
            App.Window.ToggleFullScreen();
            e.Handled = true;
            return;
        }
        if (!CanControl)
        {
            return;
        }
        Engine.Key(true, (ushort)e.Key, Down(VirtualKey.Control), e.KeyStatus.IsMenuKeyDown || Down(VirtualKey.Menu),
            Down(VirtualKey.Shift), e.KeyStatus.WasKeyDown);
        // Tab, arrows and the rest go to the iPhone, not to focus moves.
        e.Handled = true;
    }

    private void OnStageKeyUp(object sender, KeyRoutedEventArgs e)
    {
        if (!CanControl)
        {
            return;
        }
        Engine.Key(false, (ushort)e.Key, Down(VirtualKey.Control), e.KeyStatus.IsMenuKeyDown || Down(VirtualKey.Menu),
            Down(VirtualKey.Shift), false);
        e.Handled = true;
    }

    private void OnStageChar(UIElement sender, CharacterReceivedRoutedEventArgs e)
    {
        if (!CanControl)
        {
            return;
        }
        char c = e.Character;
        uint cp;
        if (char.IsHighSurrogate(c))
        {
            _highSurrogate = c;
            return;
        }
        if (char.IsLowSurrogate(c) && _highSurrogate != '\0')
        {
            cp = (uint)char.ConvertToUtf32(_highSurrogate, c);
            _highSurrogate = '\0';
        }
        else
        {
            cp = c;
        }
        Engine.Char(cp, Down(VirtualKey.Control), Down(VirtualKey.Menu));
        e.Handled = true;
    }

    private void OnStageLosingFocus(UIElement sender, LosingFocusEventArgs e)
    {
        // A held finger lifts when the window loses the keyboard.
        if (_pointerDown)
        {
            _pointerDown = false;
            var (x, y) = Norm(_lastPoint);
            Engine.Pointer(2, x, y);
        }
    }

    // ----- dock -----

    private void OnDockBack(object sender, RoutedEventArgs e) => Actions.Press("back");

    private void OnDockHome(object sender, RoutedEventArgs e) => Actions.Press("home");

    private void OnDockApps(object sender, RoutedEventArgs e) => Actions.Press("recent");

    private void OnDockRotate(object sender, RoutedEventArgs e) => Actions.Rotate();

    private void OnDockKeyboard(object sender, RoutedEventArgs e) => _ = Actions.ToggleKeyboardAsync();

    private void OnDockLock(object sender, RoutedEventArgs e) => _ = Actions.LockAsync();

    // ----- tilt: the iPhone turns towards the mouse, or with the real iPhone -----

    public void RefreshTiltMode()
    {
        var r = E.Run(new { cmd = "dev_state" });
        _tiltMode = (r["prefs"] as JsonObject)?.Str("tiltMode") ?? "off";
        if (_tiltMode == "off")
        {
            _tiltTarget = Vector2.Zero;
        }
        StartTilt();
    }

    private void StartTilt()
    {
        if (!_rendering)
        {
            _rendering = true;
            CompositionTarget.Rendering += OnRendering;
        }
    }

    private void StopTilt()
    {
        if (_rendering)
        {
            _rendering = false;
            CompositionTarget.Rendering -= OnRendering;
        }
    }

    private void OnRendering(object? sender, object e)
    {
        if (_tiltMode == "mouse" && PhoneFrame.Visibility == Visibility.Visible)
        {
            // Relative to the phone's centre, over half the page: the side
            // under the mouse comes towards you (12 degrees at most).
            double cx = PageRoot.ActualWidth / 2, cy = StageHost.ActualHeight / 2;
            double dx = Math.Clamp((_pagePointer.X - cx) / Math.Max(1, PageRoot.ActualWidth / 2), -1, 1);
            double dy = Math.Clamp((_pagePointer.Y - cy) / Math.Max(1, PageRoot.ActualHeight / 2), -1, 1);
            _tiltTarget = new Vector2((float)(-dx * 12), (float)(dy * 12));
        }
        else if (_tiltMode == "motion")
        {
            var r = E.Run(new { cmd = "motion_tilt" });
            if (r.Bool("fresh"))
            {
                _tiltTarget = new Vector2((float)r.Num("yaw"), (float)r.Num("pitch"));
            }
        }
        else
        {
            _tiltTarget = Vector2.Zero;
        }

        _tilt += (_tiltTarget - _tilt) * 0.15f;
        if (!_spinDrag)
        {
            _spinVel *= 0.9f;
            if (_spinVel.LengthSquared() < 0.25f)
            {
                _spinVel = Vector2.Zero;
                _spin += (_spinTarget - _spin) * 0.12f;
            }
            else
            {
                _spin += _spinVel;
                _spin.Y = Math.Clamp(_spin.Y, -70f, 70f);
                SnapSpin();
            }
        }
        bool spinSettled = !_spinDrag && _spinVel == Vector2.Zero && (_spinTarget - _spin).LengthSquared() < 0.0004f;
        if (spinSettled)
        {
            // Whole turns are the same face: keep the numbers small.
            _spinTarget.X %= 360f;
            _spin = _spinTarget;
        }
        if (_tiltMode == "off" && _tilt.LengthSquared() < 0.0004f && spinSettled)
        {
            _tilt = Vector2.Zero;
            StopTilt();
        }
        Tilt.CenterX = PhoneFrame.ActualWidth / 2;
        Tilt.CenterY = PhoneFrame.ActualHeight / 2;
        // Yaw turns about the vertical axis, pitch about the horizontal one.
        Tilt.RotationY = -_tilt.X + _spin.X;
        Tilt.RotationX = _tilt.Y + _spin.Y;
        ShowFace();
    }

    // ----- the body: sides and back, so the iPhone can be turned round -----

    private readonly List<Border> _sides = [];
    private (double W, double H, double R) _bodySize;
    private bool _showingBack;

    /// <summary>
    /// Gives the phone its thickness (about 11% of its width, as an iPhone):
    /// rings of the frame's shape stacked behind the screen make the sides,
    /// and the back sits at the far end, turned round, with the camera.
    /// </summary>
    private void BuildBody(double w, double h, double radius)
    {
        if (w < 20 || h < 20 || Math.Abs(_bodySize.W - w) + Math.Abs(_bodySize.H - h) + Math.Abs(_bodySize.R - radius) < 0.5)
        {
            return;
        }
        _bodySize = (w, h, radius);
        double depth = Math.Min(w, h) * 0.11;
        int n = (int)Math.Clamp(Math.Ceiling(depth / 1.5), 6, 40);

        PhoneSides.Children.Clear();
        _sides.Clear();
        for (int i = 0; i < n; i++)
        {
            double t = n == 1 ? 0 : i / (double)(n - 1);
            // A brushed metal band: brighter towards the middle of the side.
            double light = Math.Sin(Math.PI * t);
            byte c(double a, double b) => (byte)Math.Round(a + (b - a) * light);
            var ring = new Border
            {
                CornerRadius = new CornerRadius(radius),
                BorderThickness = new Thickness(Math.Max(2.5, depth / n * 1.6)),
                BorderBrush = new SolidColorBrush(Color.FromArgb(255, c(0x2A, 0x6C), c(0x2D, 0x71), c(0x32, 0x79))),
                Transform3D = new CompositeTransform3D { TranslateZ = -depth * (i + 0.5) / n },
            };
            _sides.Add(ring);
            PhoneSides.Children.Add(ring);
        }

        PhoneBack.Children.Clear();
        BackTransform.CenterX = w / 2;
        BackTransform.CenterY = h / 2;
        BackTransform.TranslateZ = -depth;
        double u = Math.Min(w, h);
        PhoneBack.Children.Add(new Border
        {
            CornerRadius = new CornerRadius(radius),
            BorderThickness = new Thickness(1.5),
            BorderBrush = new SolidColorBrush(Color.FromArgb(0x40, 0xFF, 0xFF, 0xFF)),
            Background = new LinearGradientBrush
            {
                StartPoint = new Windows.Foundation.Point(0, 0),
                EndPoint = new Windows.Foundation.Point(1, 1),
                GradientStops =
                {
                    new GradientStop { Color = Color.FromArgb(255, 0x34, 0x39, 0x41), Offset = 0 },
                    new GradientStop { Color = Color.FromArgb(255, 0x22, 0x25, 0x2B), Offset = 0.55 },
                    new GradientStop { Color = Color.FromArgb(255, 0x1A, 0x1C, 0x21), Offset = 1 },
                },
            },
        });
        PhoneBack.Children.Add(CameraModule(u));
        ShowFace(force: true);
    }

    /// <summary>The camera island: two lenses on a diagonal, the flash and the microphone.</summary>
    private static Border CameraModule(double u)
    {
        double size = u * 0.40;
        var canvas = new Canvas { Width = size, Height = size };
        void Dot(double cx, double cy, double d, Brush fill, Brush? stroke = null, double strokeWidth = 0)
        {
            var e = new Ellipse { Width = d, Height = d, Fill = fill, Stroke = stroke, StrokeThickness = strokeWidth };
            Canvas.SetLeft(e, cx * size - d / 2);
            Canvas.SetTop(e, cy * size - d / 2);
            canvas.Children.Add(e);
        }
        void Lens(double cx, double cy)
        {
            Dot(cx, cy, u * 0.165, new SolidColorBrush(Color.FromArgb(255, 0x0C, 0x0D, 0x10)),
                new SolidColorBrush(Color.FromArgb(255, 0x5E, 0x64, 0x6D)), Math.Max(1, u * 0.012));
            Dot(cx, cy, u * 0.095, new SolidColorBrush(Color.FromArgb(255, 0x16, 0x1D, 0x2B)),
                new SolidColorBrush(Color.FromArgb(255, 0x26, 0x2C, 0x36)), Math.Max(1, u * 0.008));
            Dot(cx, cy, u * 0.04, new SolidColorBrush(Color.FromArgb(255, 0x24, 0x34, 0x52)));
            Dot(cx - 0.035, cy - 0.035, u * 0.018, new SolidColorBrush(Color.FromArgb(0x80, 0xFF, 0xFF, 0xFF)));
        }
        Lens(0.29, 0.29);
        Lens(0.71, 0.71);
        Dot(0.72, 0.28, u * 0.06, new SolidColorBrush(Color.FromArgb(255, 0xE9, 0xE2, 0xCC)),
            new SolidColorBrush(Color.FromArgb(255, 0x8A, 0x86, 0x7C)), 1);
        Dot(0.28, 0.72, u * 0.022, new SolidColorBrush(Color.FromArgb(255, 0x0A, 0x0A, 0x0C)));
        return new Border
        {
            Width = size,
            Height = size,
            HorizontalAlignment = HorizontalAlignment.Left,
            VerticalAlignment = VerticalAlignment.Top,
            Margin = new Thickness(u * 0.05),
            CornerRadius = new CornerRadius(u * 0.10),
            BorderThickness = new Thickness(1),
            BorderBrush = new SolidColorBrush(Color.FromArgb(0x30, 0xFF, 0xFF, 0xFF)),
            Background = new SolidColorBrush(Color.FromArgb(255, 0x3A, 0x3F, 0x48)),
            Child = canvas,
        };
    }

    /// <summary>
    /// XAML draws in tree order, not by depth: turned past the side, the
    /// back goes on top and the rings draw from the front to the back.
    /// </summary>
    private void ShowFace(bool force = false)
    {
        double yaw = Tilt.RotationY * Math.PI / 180, pitch = Tilt.RotationX * Math.PI / 180;
        bool back = Math.Cos(yaw) * Math.Cos(pitch) < 0;
        if (back == _showingBack && !force)
        {
            return;
        }
        _showingBack = back;
        PhoneBack.Visibility = back ? Visibility.Visible : Visibility.Collapsed;
        Canvas.SetZIndex(PhoneBack, back ? 10 : 0);
        for (int i = 0; i < _sides.Count; i++)
        {
            Canvas.SetZIndex(_sides[i], back ? i : _sides.Count - i);
        }
        // The video's swap chain stays attached while its panel is collapsed.
        foreach (var front in new UIElement[] { Bezel, Screen })
        {
            front.Visibility = back ? Visibility.Collapsed : Visibility.Visible;
        }
        Island.Opacity = back ? 0 : 1;
    }

    // ----- turning the iPhone round with the mouse -----

    private bool _spinDrag;
    private Vector2 _spin, _spinTarget, _spinVel;
    private Windows.Foundation.Point _spinLast;

    private bool IsInside(object? source, DependencyObject container)
    {
        for (var d = source as DependencyObject; d is not null; d = VisualTreeHelper.GetParent(d))
        {
            if (d == container)
            {
                return true;
            }
        }
        return false;
    }

    private void OnSpinPressed(object sender, PointerRoutedEventArgs e)
    {
        // The picture is the iPhone's touch screen; the rest of the stage turns it.
        if ((_view == View.Mirroring && !_showingBack && IsInside(e.OriginalSource, StageInput))
            || !e.GetCurrentPoint(StageHost).Properties.IsLeftButtonPressed)
        {
            return;
        }
        _spinDrag = StageHost.CapturePointer(e.Pointer);
        if (!_spinDrag)
        {
            return;
        }
        _spinLast = e.GetCurrentPoint(StageHost).Position;
        _spinVel = Vector2.Zero;
        _spinTarget = _spin;
        StartTilt();
        e.Handled = true;
    }

    private void OnSpinMoved(object sender, PointerRoutedEventArgs e)
    {
        if (!_spinDrag)
        {
            return;
        }
        var p = e.GetCurrentPoint(StageHost).Position;
        var delta = new Vector2((float)(p.X - _spinLast.X) * 0.45f, (float)(_spinLast.Y - p.Y) * 0.3f);
        _spinLast = p;
        _spin += delta;
        _spin.Y = Math.Clamp(_spin.Y, -70f, 70f);
        _spinVel = _spinVel * 0.5f + delta * 0.5f;
        e.Handled = true;
    }

    private void OnSpinReleased(object sender, PointerRoutedEventArgs e)
    {
        if (!_spinDrag)
        {
            return;
        }
        _spinDrag = false;
        StageHost.ReleasePointerCaptures();
        SnapSpin();
        StartTilt();
    }

    /// <summary>It settles on the nearest face, front or back, upright.</summary>
    private void SnapSpin()
    {
        float ahead = _spin.X + _spinVel.X * 8f;
        _spinTarget = new Vector2(MathF.Round(ahead / 180f) * 180f, 0f);
    }

    private void OnSpinDoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if (_view == View.Mirroring && !_showingBack && IsInside(e.OriginalSource, StageInput))
        {
            return;
        }
        // Back to the front, the short way round.
        float turns = MathF.Round(_spin.X / 360f) * 360f;
        _spinVel = Vector2.Zero;
        _spinTarget = new Vector2(turns, 0f);
        StartTilt();
    }
}

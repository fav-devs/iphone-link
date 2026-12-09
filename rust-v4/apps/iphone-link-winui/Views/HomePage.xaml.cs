using System.Numerics;
using System.Text.Json.Nodes;
using IPhoneLink.Core;
using Microsoft.UI.Composition;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Hosting;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.System;
using Windows.UI.Core;

namespace IPhoneLink.Views;

/// <summary>
/// The launch screen (pick the iPhone, USB or Wi-Fi, start) and the stage
/// (the iPhone in its frame, the connect steps, the dock).
/// </summary>
public sealed partial class HomePage : Page
{
    private static Engine E => Engine.Shared;

    private nint _swapChain;
    private bool _syncingDevices;
    private bool _pointerDown;
    private Windows.Foundation.Point _lastPoint;
    private char _highSurrogate;

    // Tilt (off, mouse or motion), eased towards its target every frame.
    private string _tiltMode = "off";
    private Vector2 _tilt;
    private Vector2 _tiltTarget;
    private bool _rendering;
    private Windows.Foundation.Point _pagePointer;

    private CompositionRoundedRectangleGeometry? _screenClip;

    public HomePage()
    {
        InitializeComponent();
        TransportSegmented.SelectedIndex = E.Settings.Str("transport") == "wifi" ? 1 : 0;

        Loaded += (_, _) =>
        {
            E.StateChanged += OnState;
            E.VideoChanged += OnVideo;
            E.DevicesChanged += OnDevices;
            E.SettingsChanged += OnSettings;
            OnSettings(E.Settings);
            OnDevices(E.Devices);
            OnState(E.State);
            OnVideo(E.Video);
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

    // ================= launch =================

    private string Transport => TransportSegmented.SelectedIndex == 1 ? "wifi" : "usb";

    private void OnSettings(JsonObject s)
    {
        int index = s.Str("transport") == "wifi" ? 1 : 0;
        if (TransportSegmented.SelectedIndex != index)
        {
            TransportSegmented.SelectedIndex = index;
        }
        LayoutPhone();
        UpdateDock();
    }

    private async void OnTransportChanged(object sender, SelectionChangedEventArgs e)
    {
        bool wifi = Transport == "wifi";
        WifiCard.Visibility = wifi ? Visibility.Visible : Visibility.Collapsed;
        NoDevicesHint.Text = wifi
            ? "Set up Wi-Fi below with the cable plugged in once, or scan the network."
            : "Plug it in with a cable, unlock it and tap Trust.";
        if (E.Settings.ContainsKey("transport") && E.Settings.Str("transport") != Transport)
        {
            await E.SetAsync(new { transport = Transport });
        }
    }

    private void OnDevices(IReadOnlyList<DeviceCard> devices)
    {
        _syncingDevices = true;
        DeviceList.ItemsSource = devices;
        var selected = devices.FirstOrDefault(d => d.Selected) ?? devices.FirstOrDefault();
        DeviceList.SelectedItem = selected;
        _syncingDevices = false;
        NoDevices.Visibility = devices.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        DeviceList.Visibility = devices.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
    }

    private void OnDeviceSelected(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingDevices || DeviceList.SelectedItem is not DeviceCard d)
        {
            return;
        }
        _ = E.ApiAsync("POST", "/api/device/select", new { udid = d.Udid });
        // Wi-Fi only: pick the transport the iPhone can use.
        if (!d.Usb && d.Wifi && Transport == "usb")
        {
            TransportSegmented.SelectedIndex = 1;
        }
    }

    private DeviceCard? SelectedDevice => DeviceList.SelectedItem as DeviceCard;

    private void OnStart(object sender, RoutedEventArgs e) => Start("auto");

    private void OnAirPlay(object sender, RoutedEventArgs e) => Start("airplay");

    private void Start(string mode)
    {
        E.Fire(new { cmd = "start", udid = SelectedDevice?.Udid ?? "", transport = Transport, mode });
        ShowStage(true);
    }

    private void OnRefresh(object sender, RoutedEventArgs e) => E.Fire(new { cmd = "refresh" });

    private async void OnWifiSetup(object sender, RoutedEventArgs e)
    {
        App.Window?.ShowNotice(new Notice("Setting up Wi-Fi...", false, true));
        Actions.Report(await E.ApiAsync("POST", "/api/wifi/pair", new { udid = SelectedDevice?.Udid ?? "" }));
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
        if (r["ok"]?.GetValue<bool>() == true)
        {
            ShowStage(true);
        }
        else
        {
            App.Window?.ShowNotice(new Notice(r.Str("error"), true, false));
        }
    }

    // ================= stage =================

    private void ShowStage(bool stage)
    {
        if (stage && StageView.Visibility != Visibility.Visible)
        {
            _stageShownAt = DateTime.UtcNow;
        }
        LaunchView.Visibility = stage ? Visibility.Collapsed : Visibility.Visible;
        StageView.Visibility = stage ? Visibility.Visible : Visibility.Collapsed;
        if (stage)
        {
            LayoutPhone();
        }
    }

    private void OnState(MirrorState s)
    {
        if (s.Phase != Phase.Idle)
        {
            ShowStage(true);
        }
        else if (StageView.Visibility == Visibility.Visible && !JustStarted)
        {
            // Mirroring ended: back to the launch screen. Right after Start
            // the engine can still say idle for a moment.
            ShowStage(false);
        }
        UpdateOverlay();
        UpdateDock();
    }

    private DateTime _stageShownAt = DateTime.MinValue;

    private bool JustStarted => DateTime.UtcNow - _stageShownAt < TimeSpan.FromSeconds(4);

    private void OnVideo(VideoInfo v)
    {
        LayoutPhone();
        UpdateOverlay();
    }

    /// <summary>The overlay over the screen: steps, AirPlay help, or the error.</summary>
    private void UpdateOverlay()
    {
        var s = E.State;
        bool streaming = s.Phase == Phase.Streaming && E.Video.HasFrame;
        Overlay.Visibility = streaming ? Visibility.Collapsed : Visibility.Visible;
        if (streaming)
        {
            return;
        }

        bool error = s.Phase == Phase.Error;
        bool airplay = s.WaitingForAirPlay;
        OverlayRing.IsActive = !error && !airplay;
        OverlayRing.Visibility = OverlayRing.IsActive ? Visibility.Visible : Visibility.Collapsed;
        OverlayIcon.Glyph = error ? "" : airplay ? "" : "";
        string name = SelectedDevice?.Model ?? "";
        OverlayTitle.Text = error ? "Couldn't connect" : name.Length > 0 ? name : "iPhone";
        OverlayKicker.Text = error ? "Something went wrong" : airplay ? "Waiting for AirPlay from" : "Connecting to";
        OverlayKicker.Visibility = Visibility.Visible;

        StepsRow.Visibility = !error && !airplay ? Visibility.Visible : Visibility.Collapsed;
        AirPlaySteps.Visibility = airplay ? Visibility.Visible : Visibility.Collapsed;
        ErrorActions.Visibility = error ? Visibility.Visible : Visibility.Collapsed;
        CancelButton.Visibility = error ? Visibility.Collapsed : Visibility.Visible;
        OverlayDetail.Text = error
            ? (s.Error.Length > 0 ? s.Error : "Unlock the iPhone, check the cable or Wi-Fi, and try again.")
            : airplay ? "View and audio only. The PC can't control the iPhone over AirPlay." : s.Detail;

        int step = s.ConnectStep;
        SetStep(Step1Dot, Step1Icon, Step1Label, step > 1 ? 2 : 1);
        SetStep(Step2Dot, Step2Icon, Step2Label, step > 2 ? 2 : step == 2 ? 1 : 0);
        SetStep(Step3Dot, Step3Icon, Step3Label, step == 3 ? 1 : 0);
        Step1Line.Fill = step > 1 ? Brand("BrandAccentBrush") : Muted;
        Step2Line.Fill = step > 2 ? Brand("BrandAccentBrush") : Muted;
    }

    private static Brush Brand(string key) => (Brush)Application.Current.Resources[key];

    private static readonly Brush Muted = new SolidColorBrush(Microsoft.UI.ColorHelper.FromArgb(0x55, 0xFF, 0xFF, 0xFF));

    /// <summary>0 waiting, 1 now, 2 done: as the custom UI's ConnectStep.</summary>
    private static void SetStep(Border dot, FontIcon icon, TextBlock label, int state)
    {
        var accent = Brand("BrandAccentBrush");
        dot.BorderBrush = state == 0 ? Muted : accent;
        dot.Background = state == 2 ? accent : null;
        icon.Glyph = state == 2 ? "" : "";
        icon.FontSize = state == 2 ? 11 : 6;
        icon.Foreground = state == 0 ? Muted : new SolidColorBrush(Microsoft.UI.Colors.White);
        label.Opacity = state == 0 ? 0.55 : 1;
    }

    private void UpdateDock()
    {
        bool streaming = E.State.Phase == Phase.Streaming;
        bool immersive = E.Settings.Bool("immersiveMirroring");
        bool control = streaming && !E.State.AirPlay;
        Dock.Visibility = streaming ? Visibility.Visible : Visibility.Collapsed;
        Dock.IsHitTestVisible = control;
        Dock.Opacity = !control ? 0.4 : immersive && !_dockHover ? 0 : 1;
    }

    private bool _dockHover;

    private void OnPagePointerMoved(object sender, PointerRoutedEventArgs e)
    {
        _pagePointer = e.GetCurrentPoint(PageRoot).Position;
        bool near = PageRoot.ActualHeight - _pagePointer.Y < 110;
        if (near != _dockHover)
        {
            _dockHover = near;
            UpdateDock();
        }
    }

    private void OnCancel(object sender, RoutedEventArgs e)
    {
        Actions.Stop();
        ShowStage(false);
    }

    private void OnRetry(object sender, RoutedEventArgs e) =>
        Start(E.State.AirPlay || E.State.WaitingForAirPlay ? "airplay" : "auto");

    // ----- the phone's size -----

    private void OnStageSizeChanged(object sender, SizeChangedEventArgs e) => LayoutPhone();

    /// <summary>
    /// Fits the iPhone to the stage at the picture's shape. With "Zoom to
    /// fill" a landscape picture fills the stage's width and the screen
    /// crops the rest, as the Slint app.
    /// </summary>
    private void LayoutPhone()
    {
        if (StageView.Visibility != Visibility.Visible)
        {
            return;
        }
        double availW = StageHost.ActualWidth - 32;
        double availH = StageHost.ActualHeight - 24;
        if (availW < 40 || availH < 40)
        {
            return;
        }
        var v = E.Video;
        double aspect = v.Aspect;
        bool fullScreen = App.Window?.AppWindow.Presenter.Kind == Microsoft.UI.Windowing.AppWindowPresenterKind.FullScreen;
        double bezel = fullScreen ? 0 : Math.Clamp(Math.Min(availW, availH) * 0.03, 6, 12);

        double sw = Math.Min(availW - 2 * bezel, (availH - 2 * bezel) * aspect);
        double sh = sw / aspect;
        double vw = sw, vh = sh;
        bool zoom = E.Settings.Bool("zoomToFill") && v.Landscape && v.HasFrame;
        if (zoom && sw < availW - 2 * bezel)
        {
            // Fill the width; the screen shows the middle of the picture.
            sw = availW - 2 * bezel;
            vw = sw;
            vh = vw / aspect;
            sh = Math.Min(vh, availH - 2 * bezel);
        }

        PhoneFrame.Width = sw + 2 * bezel;
        PhoneFrame.Height = sh + 2 * bezel;
        Screen.Margin = new Thickness(bezel);
        StageInput.Width = vw;
        StageInput.Height = vh;

        double radius = fullScreen ? 0 : Math.Min(sw, sh) * 0.115;
        Bezel.CornerRadius = new CornerRadius(radius + bezel);
        ClipScreen(sw, sh, radius);
    }

    private void ClipScreen(double w, double h, double radius)
    {
        var visual = ElementCompositionPreview.GetElementVisual(Screen);
        var c = visual.Compositor;
        if (_screenClip is null)
        {
            _screenClip = c.CreateRoundedRectangleGeometry();
            visual.Clip = c.CreateGeometricClip(_screenClip);
        }
        _screenClip.Size = new Vector2((float)w, (float)h);
        _screenClip.CornerRadius = new Vector2((float)radius, (float)radius);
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
    }

    private void OnVideoPanelSizeChanged(object sender, SizeChangedEventArgs e) => ResizeSwapChain();

    private void OnVideoPanelScaleChanged(SwapChainPanel sender, object args) => ResizeSwapChain();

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
        if (_tiltMode == "mouse" && StageView.Visibility == Visibility.Visible)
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
        if (_tiltMode == "off" && _tilt.LengthSquared() < 0.0004f)
        {
            _tilt = Vector2.Zero;
            StopTilt();
        }
        Tilt.CenterX = PhoneFrame.ActualWidth / 2;
        Tilt.CenterY = PhoneFrame.ActualHeight / 2;
        // Yaw turns about the vertical axis, pitch about the horizontal one.
        Tilt.RotationY = -_tilt.X;
        Tilt.RotationX = _tilt.Y;
    }
}

using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.System;

namespace IPhoneLink.Views;

/// <summary>
/// The Slint app's ControlSlider: a 46-high pill with an icon, a label and
/// the value; the part left of the value is filled. Click or drag anywhere,
/// or use the arrow keys.
/// </summary>
public sealed partial class PillSlider : UserControl
{
    private int _value;
    private bool _dragging;
    private readonly Microsoft.UI.Xaml.Media.Brush _restBorder;

    public PillSlider()
    {
        InitializeComponent();
        _restBorder = Pill.BorderBrush;
    }

    public string Label
    {
        get => LabelText.Text;
        set => LabelText.Text = value;
    }

    public string Glyph
    {
        get => Icon.Glyph;
        set => Icon.Glyph = value;
    }

    public int Minimum { get; set; }

    public int Maximum { get; set; } = 100;

    public string Unit { get; set; } = "%";

    /// <summary>While the value moves.</summary>
    public event Action<int>? ValueChanged;

    /// <summary>When the drag ends: a good time to save.</summary>
    public event Action<int>? Committed;

    public int Value
    {
        get => _value;
        set
        {
            _value = Math.Clamp(value, Minimum, Maximum);
            Show();
        }
    }

    private double Ratio => Maximum > Minimum ? (double)(_value - Minimum) / (Maximum - Minimum) : 0;

    private void Show()
    {
        ValueText.Text = $"{_value}{Unit}";
        Fill.Width = Math.Max(0, Pill.ActualWidth * Ratio);
    }

    private void OnSizeChanged(object sender, SizeChangedEventArgs e) => Show();

    private void SetFromX(double x)
    {
        double r = Math.Clamp(x / Math.Max(1, Pill.ActualWidth), 0, 1);
        int v = Minimum + (int)Math.Round(r * (Maximum - Minimum));
        if (v != _value)
        {
            Value = v;
            ValueChanged?.Invoke(v);
        }
    }

    private void OnPressed(object sender, PointerRoutedEventArgs e)
    {
        var p = e.GetCurrentPoint(Pill);
        if (!p.Properties.IsLeftButtonPressed)
        {
            return;
        }
        Focus(FocusState.Pointer);
        _dragging = Pill.CapturePointer(e.Pointer);
        Pill.BorderBrush = (Microsoft.UI.Xaml.Media.Brush)Application.Current.Resources["BrandAccentBrush"];
        SetFromX(p.Position.X);
        e.Handled = true;
    }

    private void OnMoved(object sender, PointerRoutedEventArgs e)
    {
        if (_dragging)
        {
            SetFromX(e.GetCurrentPoint(Pill).Position.X);
            e.Handled = true;
        }
    }

    private void OnReleased(object sender, PointerRoutedEventArgs e)
    {
        if (_dragging)
        {
            Pill.ReleasePointerCapture(e.Pointer);
            EndDrag();
            e.Handled = true;
        }
    }

    private void OnCanceled(object sender, PointerRoutedEventArgs e)
    {
        if (_dragging)
        {
            EndDrag();
        }
    }

    private void EndDrag()
    {
        _dragging = false;
        Pill.BorderBrush = _restBorder;
        Committed?.Invoke(_value);
    }

    private void OnKeyDown(object sender, KeyRoutedEventArgs e)
    {
        int step = Math.Max(1, (Maximum - Minimum) / 20);
        int v = e.Key switch
        {
            VirtualKey.Left or VirtualKey.Down => _value - step,
            VirtualKey.Right or VirtualKey.Up => _value + step,
            VirtualKey.Home => Minimum,
            VirtualKey.End => Maximum,
            _ => int.MinValue,
        };
        if (v == int.MinValue)
        {
            return;
        }
        Value = v;
        ValueChanged?.Invoke(_value);
        Committed?.Invoke(_value);
        e.Handled = true;
    }
}

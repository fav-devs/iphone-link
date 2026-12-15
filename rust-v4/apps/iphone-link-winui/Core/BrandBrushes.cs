using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;

namespace IPhoneLink.Core;

/// <summary>
/// The brushes of Themes/Brand.xaml for code. A theme brush is looked up in
/// the theme the element shows (Settings can pick light or dark), not the
/// app's start-up theme, which is what Application.Resources[key] gives.
/// </summary>
public static class BrandBrushes
{
    public static Brush Get(string key, ElementTheme theme)
    {
        var resources = Application.Current.Resources;
        string name = theme == ElementTheme.Light ? "Light" : "Dark";
        foreach (var dictionary in resources.MergedDictionaries)
        {
            if (dictionary.ThemeDictionaries.TryGetValue(name, out var themed)
                && themed is ResourceDictionary d
                && d.TryGetValue(key, out var value)
                && value is Brush brush)
            {
                return brush;
            }
        }
        return (Brush)resources[key];
    }

    public static Brush Get(string key, FrameworkElement element) => Get(key, element.ActualTheme);
}

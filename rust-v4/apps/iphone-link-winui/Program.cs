using IPhoneLink.Core;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;

namespace IPhoneLink;

/// <summary>
/// The app's own Main (DISABLE_XAML_GENERATED_MAIN): the elevated helper of
/// "Repair the Apple driver" runs without a window, and a second launch
/// brings the open window forward.
/// </summary>
public static class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        if (args.Contains("--repair-amds-elevated"))
        {
            return Native.RepairAmdsElevated();
        }

        WinRT.ComWrappersSupport.InitializeComWrappers();
        var main = AppInstance.FindOrRegisterForKey("iPhoneLink.Main");
        if (!main.IsCurrent)
        {
            main.RedirectActivationToAsync(AppInstance.GetCurrent().GetActivatedEventArgs()).AsTask().Wait();
            return 0;
        }
        main.Activated += (_, _) => App.Window?.DispatcherQueue.TryEnqueue(() => App.Window?.BringToFront());

        Application.Start(_ =>
        {
            var context = new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread());
            SynchronizationContext.SetSynchronizationContext(context);
            _ = new App();
        });
        return 0;
    }
}

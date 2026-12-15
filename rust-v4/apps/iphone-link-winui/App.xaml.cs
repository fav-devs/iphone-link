using IPhoneLink.Core;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;

namespace IPhoneLink;

public partial class App : Application
{
    public static MainWindow? Window { get; private set; }

    public App()
    {
        InitializeComponent();
        UnhandledException += (_, e) =>
        {
            // Keep the app up: the engine runs on, and the error shows.
            ErrorLog.Write("ui", e.Exception);
            e.Handled = true;
            Window?.ShowNotice(new Notice(e.Message, true, false));
        };
        AppDomain.CurrentDomain.UnhandledException += (_, e) => ErrorLog.Write("crash", e.ExceptionObject);
        TaskScheduler.UnobservedTaskException += (_, e) =>
        {
            ErrorLog.Write("task", e.Exception);
            e.SetObserved();
        };
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        Engine.Shared.Start(DispatcherQueue.GetForCurrentThread());
        Window = new MainWindow();
        Window.Activate();
    }
}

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
            e.Handled = true;
            Window?.ShowNotice(new Notice(e.Message, true, false));
        };
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        Engine.Shared.Start(DispatcherQueue.GetForCurrentThread());
        Window = new MainWindow();
        Window.Activate();
    }
}

using Microsoft.UI.Dispatching;
using Microsoft.Windows.AppLifecycle;

namespace ContainerUI;

public static class Program
{
    private const string InstanceKey = "ContainerUI.Main";

    [STAThread]
    private static int Main(string[] args)
    {
        WinRT.ComWrappersSupport.InitializeComWrappers();

        // One copy at a time: a second launch hands its activation to the running copy and exits.
        var main = AppInstance.FindOrRegisterForKey(InstanceKey);
        if (!main.IsCurrent)
        {
            var activation = AppInstance.GetCurrent().GetActivatedEventArgs();
            Task.Run(() => main.RedirectActivationToAsync(activation).AsTask()).Wait(TimeSpan.FromSeconds(10));
            return 0;
        }

        main.Activated += (_, e) => App.Instance?.OnRedirectedActivation(e);

        Microsoft.UI.Xaml.Application.Start(p =>
        {
            SynchronizationContext.SetSynchronizationContext(new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread()));
            _ = new App();
        });
        return 0;
    }
}

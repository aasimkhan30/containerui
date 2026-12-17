using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace ContainerUI.Services;

public static class Dialogs
{
    private static bool _open;

    /// <summary>Asks before an action that stops or deletes something.</summary>
    public static async Task<bool> ConfirmAsync(string title, string message, string action)
    {
        var dialog = Create(title, new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap });
        dialog.PrimaryButtonText = action;
        dialog.CloseButtonText = "Cancel";
        dialog.DefaultButton = ContentDialogButton.Close;
        return await ShowAsync(dialog) == ContentDialogResult.Primary;
    }

    public static ContentDialog Create(string title, object content) => new()
    {
        Title = title,
        Content = content,
        XamlRoot = App.Instance!.Window.Content.XamlRoot,
        RequestedTheme = ((FrameworkElement)App.Instance.Window.Content).ActualTheme,
        Style = (Style)Application.Current.Resources["DefaultContentDialogStyle"],
    };

    public static async Task<ContentDialogResult> ShowAsync(ContentDialog dialog)
    {
        // Only one dialog can be open at a time.
        if (_open) return ContentDialogResult.None;
        _open = true;
        try { return await dialog.ShowAsync(); }
        finally { _open = false; }
    }
}

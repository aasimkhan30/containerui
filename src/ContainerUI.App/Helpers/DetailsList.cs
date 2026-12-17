using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace ContainerUI.Helpers;

/// <summary>Builds label / value rows for detail views.</summary>
public static class DetailsList
{
    public static void Fill(Panel panel, IEnumerable<(string Label, object? Value)> rows, double labelWidth = 180)
    {
        panel.Children.Clear();
        foreach (var (label, value) in rows)
        {
            var grid = new Grid { ColumnSpacing = 16, Padding = new Thickness(0, 6, 0, 6) };
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(labelWidth) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            grid.Children.Add(new TextBlock
            {
                Text = label,
                TextWrapping = TextWrapping.Wrap,
                Foreground = (Brush)Application.Current.Resources["TextFillColorSecondaryBrush"],
            });
            var content = value as UIElement ?? Text(value?.ToString());
            Grid.SetColumn((FrameworkElement)content, 1);
            grid.Children.Add(content);
            panel.Children.Add(grid);
        }
    }

    public static TextBlock Text(string? text, bool mono = false)
    {
        var block = new TextBlock
        {
            Text = string.IsNullOrWhiteSpace(text) ? "—" : text,
            TextWrapping = TextWrapping.Wrap,
            IsTextSelectionEnabled = true,
        };
        if (mono) block.FontFamily = (FontFamily)Application.Current.Resources["MonoFont"];
        return block;
    }

    public static StackPanel Lines(IEnumerable<string> lines, bool mono = false)
    {
        var panel = new StackPanel { Spacing = 2 };
        foreach (var line in lines) panel.Children.Add(Text(line, mono));
        if (panel.Children.Count == 0) panel.Children.Add(Text(null));
        return panel;
    }
}

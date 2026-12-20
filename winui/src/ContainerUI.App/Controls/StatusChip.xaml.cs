using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace ContainerUI.Controls;

public enum ChipKind { Neutral, Good, Bad, Warn }

public sealed partial class StatusChip : UserControl
{
    public static readonly DependencyProperty TextProperty =
        DependencyProperty.Register(nameof(Text), typeof(string), typeof(StatusChip), new PropertyMetadata("", (d, _) => ((StatusChip)d).Apply()));

    public static readonly DependencyProperty KindProperty =
        DependencyProperty.Register(nameof(Kind), typeof(ChipKind), typeof(StatusChip), new PropertyMetadata(ChipKind.Neutral, (d, _) => ((StatusChip)d).Apply()));

    public StatusChip()
    {
        InitializeComponent();
        Label.RegisterPropertyChangedCallback(TextBlock.ForegroundProperty, (_, _) => Dot.Fill = Label.Foreground);
        Apply();
    }

    public string Text { get => (string)GetValue(TextProperty); set => SetValue(TextProperty, value); }
    public ChipKind Kind { get => (ChipKind)GetValue(KindProperty); set => SetValue(KindProperty, value); }

    private void Apply()
    {
        if (Chip is null) return;
        Label.Text = Text;
        Chip.Style = (Style)Resources[$"{Kind}Chip"];
        Label.Style = (Style)Resources[$"{Kind}Text"];
        Dot.Fill = Label.Foreground;
    }
}

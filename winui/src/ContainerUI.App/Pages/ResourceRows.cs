using ContainerUI.Core.Models;
using ContainerUI.Helpers;

namespace ContainerUI.Pages;

public sealed class ImageRow(ImageSummary model, IReadOnlyList<string> usedBy)
{
    public ImageSummary Model { get; } = model;
    public IReadOnlyList<string> UsedBy { get; } = usedBy;
    public ImageRow Self => this;
    public string Key => Model.Id + "|" + Model.Reference;
    public string Repository => Model.Repository;
    public string Tag => Model.Tag;
    public string ShortId => Model.ShortId;
    public string Size => Fmt.Size(Model.Size);
    public string Created => Fmt.Ago(Model.Created);
    public string UsedByText => UsedBy.Count == 0 ? "Not used" : Fmt.Count(UsedBy.Count, "container");
    public string Signature => $"{Key}|{Model.Size}|{string.Join(',', UsedBy)}";
}

public sealed class VolumeRow(VolumeSummary model, IReadOnlyList<string> usedBy)
{
    public VolumeSummary Model { get; } = model;
    public IReadOnlyList<string> UsedBy { get; } = usedBy;
    public VolumeRow Self => this;
    public string Name => Model.Name;
    public string Project => Model.Labels.GetValueOrDefault(ComposeLabels.Project) is { } p ? $"Compose project {p}" : "";
    public string Driver => Model.Driver;
    public string Size => Fmt.Size(Model.Size);
    public string Created => Fmt.Ago(Model.Created);
    public string UsedByText => UsedBy.Count == 0 ? "Not used" : string.Join(", ", UsedBy);
    public string Signature => $"{Name}|{Model.Size}|{UsedByText}";
}

public sealed class NetworkRow(NetworkSummary model)
{
    public NetworkSummary Model { get; } = model;
    public NetworkRow Self => this;
    public string Name => Model.Name;
    public string Subtitle => Model.IsBuiltIn ? "Built in" : Model.Labels.GetValueOrDefault(ComposeLabels.Project) is { } p ? $"Compose project {p}" : "";
    public string Driver => Model.Driver;
    public string Subnet => Fmt.Dash(Model.Subnet);
    public string Gateway => Fmt.Dash(Model.Gateway);
    public string Containers => Model.Containers.Count.ToString();
    public bool CanDelete => !Model.IsBuiltIn;
    public string Signature => $"{Model.Id}|{Model.Subnet}|{string.Join(',', Model.Containers.Select(c => c.Name + c.IPv4))}";
}

using ContainerUI.Core.Models;

namespace ContainerUI.Core.Docker;

/// <summary>Compose project actions done through the engine API, so they work without the Compose CLI.</summary>
public static class ComposeActions
{
    private static IEnumerable<ContainerSummary> InProject(IEnumerable<ContainerSummary> all, string project) =>
        all.Where(c => c.ComposeProject == project).OrderBy(c => c.Created);

    public static async Task StartAsync(DockerApiClient api, string project, CancellationToken ct)
    {
        // Start in creation order, which follows the order Compose created them in (dependencies first).
        foreach (var c in InProject(await api.ListContainersAsync(ct), project).Where(c => !c.IsRunning))
            await api.StartContainerAsync(c.Id, ct);
    }

    public static async Task StopAsync(DockerApiClient api, string project, CancellationToken ct)
    {
        var running = InProject(await api.ListContainersAsync(ct), project).Where(c => c.IsRunning);
        await Task.WhenAll(running.Select(c => api.StopContainerAsync(c.Id, ct)));
    }

    public static async Task RestartAsync(DockerApiClient api, string project, CancellationToken ct)
    {
        foreach (var c in InProject(await api.ListContainersAsync(ct), project))
            await api.RestartContainerAsync(c.Id, ct);
    }

    /// <summary>Like "compose down": removes the project's containers and networks. Volumes are kept.</summary>
    public static async Task DownAsync(DockerApiClient api, string project, CancellationToken ct)
    {
        var containers = InProject(await api.ListContainersAsync(ct), project).ToList();
        await Task.WhenAll(containers.Where(c => c.IsRunning).Select(c => api.StopContainerAsync(c.Id, ct)));
        await Task.WhenAll(containers.Select(c => api.RemoveContainerAsync(c.Id, force: true, ct)));
        foreach (var n in (await api.ListNetworksAsync(ct)).Where(n => n.Labels.GetValueOrDefault(ComposeLabels.Project) == project))
        {
            try { await api.RemoveNetworkAsync(n.Id, ct); }
            catch (DockerApiException e) when (e.IsNotFound) { }
        }
    }
}

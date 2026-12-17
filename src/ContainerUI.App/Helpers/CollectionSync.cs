using System.Collections.ObjectModel;

namespace ContainerUI.Helpers;

public static class CollectionSync
{
    /// <summary>
    /// Updates a bound collection to match new items in place, so lists keep their scroll position
    /// and state when live updates arrive.
    /// </summary>
    public static void Sync<T, TKey>(ObservableCollection<T> target, IReadOnlyList<T> source, Func<T, TKey> key, Func<T, T, bool> same)
        where TKey : notnull
    {
        var keep = source.Select(key).ToHashSet();
        for (var i = target.Count - 1; i >= 0; i--)
            if (!keep.Contains(key(target[i]))) target.RemoveAt(i);

        for (var i = 0; i < source.Count; i++)
        {
            var k = key(source[i]);
            var existing = -1;
            for (var j = i; j < target.Count; j++)
                if (EqualityComparer<TKey>.Default.Equals(key(target[j]), k)) { existing = j; break; }

            if (existing < 0) { target.Insert(i, source[i]); continue; }
            if (existing != i) target.Move(existing, i);
            if (!same(target[i], source[i])) target[i] = source[i];
        }
        while (target.Count > source.Count) target.RemoveAt(target.Count - 1);
    }
}

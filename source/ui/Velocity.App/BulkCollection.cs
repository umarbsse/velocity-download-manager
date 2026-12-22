using System.Collections.ObjectModel;
using System.Collections.Specialized;
using System.ComponentModel;

namespace Velocity.App;

/// <summary>
/// An observable collection that can add many items with one change
/// notification. Adding 10,000 downloads one by one to a sorted, filtered view
/// re-sorts and re-lays out the list 10,000 times; one reset does it once.
/// </summary>
public sealed class BulkCollection<T> : ObservableCollection<T>
{
    public void AddRange(IEnumerable<T> items)
    {
        CheckReentrancy();
        int before = Count;
        foreach (var i in items) Items.Add(i);
        if (Count == before) return;
        OnPropertyChanged(new PropertyChangedEventArgs(nameof(Count)));
        OnPropertyChanged(new PropertyChangedEventArgs("Item[]"));
        OnCollectionChanged(new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Reset));
    }
}

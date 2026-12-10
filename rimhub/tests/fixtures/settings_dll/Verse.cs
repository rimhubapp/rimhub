// Stand-ins for the game's Scribe API, with the same shapes, so the fixture needs nothing from
// RimWorld. Bodies are empty: only the IL that calls them matters.
using System.Collections.Generic;

namespace Verse
{
    public enum LookMode { Undefined, Value, Deep, Reference, Def }

    public abstract class ModSettings
    {
        public virtual void ExposeData() { }
    }

    public static class Scribe_Values
    {
        public static void Look<T>(ref T value, string label, T defaultValue = default(T), bool forceSave = false) { }
    }

    public static class Scribe_Collections
    {
        public static void Look<T>(ref List<T> list, string label, LookMode lookMode = LookMode.Undefined, params object[] ctorArgs) { }
    }
}

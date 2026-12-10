// A made-up mod's settings, covering the shapes RimHub reads: a default passed to Look, a
// default left out (so the field initializer is the one a fresh file gets), each value type,
// an enum and a list.
using System.Collections.Generic;
using Verse;

namespace Fixture
{
    public enum RaidMode { Calm, Normal, Brutal }

    public class BaseSettings : ModSettings
    {
        public bool baseFlag = true;

        public override void ExposeData()
        {
            Scribe_Values.Look(ref baseFlag, "baseFlag", true);
        }
    }

    public class MadeUpSettings : BaseSettings
    {
        public bool enabled = true;
        public int maxRaid = 12;
        public int minRaid = 3;
        public int offset;
        public float chance = 0.25f;
        public double scale = 1.5;
        public string greeting = "hello";
        public string nickname;
        public RaidMode mode = RaidMode.Brutal;
        public List<string> tags = new List<string>();
        public long big = 5000000000;

        public override void ExposeData()
        {
            base.ExposeData();
            Scribe_Values.Look(ref enabled, "enabled", true);
            Scribe_Values.Look(ref maxRaid, "maxRaid", 12);
            // No default given: the game reads it as 0, but a fresh file gets the initializer.
            Scribe_Values.Look(ref minRaid, "minRaid");
            Scribe_Values.Look(ref offset, "offsetKey", -5);
            Scribe_Values.Look(ref chance, "chance", 0.25f);
            Scribe_Values.Look(ref scale, "scale", 1.5);
            Scribe_Values.Look(ref greeting, "greeting", "hello");
            Scribe_Values.Look(ref nickname, "nickname", null);
            Scribe_Values.Look(ref mode, "mode", RaidMode.Normal);
            Scribe_Values.Look(ref big, "big", 5000000000);
            Scribe_Collections.Look(ref tags, "tags", LookMode.Value);
        }
    }
}

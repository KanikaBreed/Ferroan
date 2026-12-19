// P4.F3.2's speaker: this section's calls, nothing else.
default
{
    state_entry()
    {
        llRegionSayTo("00000000-0000-0000-0000-00000000b361", 2147483647, "rso debug sayto");
    }
}

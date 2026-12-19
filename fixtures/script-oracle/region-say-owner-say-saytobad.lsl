// P4.F3.2's speaker: this section's calls, nothing else.
default
{
    state_entry()
    {
        llRegionSayTo("not-a-uuid", 7, "rso bad sayto");
    }
}

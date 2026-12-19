// Q507 (P4.G12.10): one link-unlink section's caller script — the
// operation and the delivery proof. The identity is baked in so the
// recording attributes every say to its script, and the arrival change
// the rez brings is one of the masks the handler names.
default
{
    state_entry()
    {
        llCreateLink("00000000-0000-0000-0000-000050700002", 0);
        llSay(0, "CALLER done");
    }
    changed(integer c)
    {
        llSay(0, "CALLER changed " + (string)c);
    }
}

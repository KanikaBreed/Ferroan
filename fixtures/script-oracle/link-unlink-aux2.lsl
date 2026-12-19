// Q507 (P4.G12.10): one link-unlink section's aux script — the entry
// line and the delivery proof on a child part. The identity is baked in
// so the recording attributes every say to its script.
default
{
    state_entry()
    {
        llSay(0, "AUX2 ready");
    }
    changed(integer c)
    {
        llSay(0, "AUX2 changed " + (string)c);
    }
}

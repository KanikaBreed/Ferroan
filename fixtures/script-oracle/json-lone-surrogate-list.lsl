// P4.F2.6 (Q360): llJson2List of a lone \ud800 escape stops the script.
default
{
    state_entry()
    {
        llSay(0, "before");
        list v = llJson2List("[\"\\ud800\"]");
    }
}